use super::*;
use crate::function::{EvaluationContext, EvaluationState, FunctionScope, compile, compile::compile_program, compile_with_literal_inputs};
use craft_material_document::{FunctionGraph, GraphInstance, GraphPort, Value, ValueType};
use std::collections::BTreeMap;

fn frame(variables: &BTreeMap<String, Value>) -> EvaluationContext<'_> {
    EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.25, 0.75],
        size: [8.0, 4.0],
        images: &[],
        image_formats: &[],
        tile: true,
        variables,
    }
}

#[test]
fn shared_pixel_code_rebinds_seed_and_parameters() {
    let mut graph = FunctionGraph::input("sample_scale", ValueType::Float);
    let scale = graph.output.unwrap();
    let unit = graph.add_constant(Value::Float(1.0));
    let draw = graph.add("rand", &[unit], None);
    graph.output = Some(graph.add("mul", &[draw, scale], None));
    let full = BTreeMap::from([("sample_scale".into(), Value::Float(1.0))]);
    let first = frame(&full);
    let half = BTreeMap::from([("sample_scale".into(), Value::Float(0.5))]);
    let second = frame(&half);
    let original = compile_program(&graph, 18, &[], Some(&first)).unwrap();
    graph.nodes[0].pos = [20.0, 42.0];
    let edited = compile_program(&graph, 19, &[], Some(&second)).unwrap();

    assert!(Arc::ptr_eq(&original.code, &edited.code));
    let mut state = EvaluationState::default();
    let initial = original.evaluate_pixel(&first, &mut state).unwrap();
    let reseeded = edited.evaluate_pixel(&first, &mut state).unwrap();
    let scaled = edited.evaluate_pixel(&second, &mut state).unwrap();
    assert_ne!(initial, reseeded);
    assert_eq!(scaled, Value::Float(reseeded.as_f32().unwrap() * 0.5));
    assert_eq!(original.evaluate_pixel(&first, &mut state).unwrap(), initial);
}

#[test]
fn equivalent_graphs_share_code_but_report_their_own_source_nodes() {
    let mut shared = FunctionGraph::input("shared_amount", ValueType::Float);
    let amount = shared.output.unwrap();
    let expression = shared.add("abs", &[amount], None);
    shared.output = Some(shared.add("add", &[expression, expression], None));

    let mut expanded = FunctionGraph::constant(Value::Float(7.5));
    let disconnected = expanded.output.unwrap();
    let left = expanded.add("get_float1", &[], Some(Value::Text("shared_amount".into())));
    let first = expanded.add("abs", &[left], None);
    let right = expanded.add("get_float1", &[], Some(Value::Text("shared_amount".into())));
    let second = expanded.add("abs", &[right], None);
    expanded.output = Some(expanded.add("add", &[first, second], None));
    expanded.nodes.reverse();

    let original = compile(&shared, 0).unwrap();
    let mut state = EvaluationState::default();
    for seed in [11, 12] {
        let reused = compile(&expanded, seed).unwrap();
        assert!(Arc::ptr_eq(&original.code, &reused.code));
        assert_eq!(reused.node_type(disconnected), None);
        assert_eq!(reused.node_type(first), Some(original.output_type()));
        assert_eq!(reused.node_type(second), Some(original.output_type()));
        let values = BTreeMap::from([("shared_amount".into(), Value::Float(-1.5))]);
        assert_eq!(reused.evaluate(&frame(&values), &mut state).unwrap(), Value::Float(3.0));

        let invalid = BTreeMap::from([("shared_amount".into(), Value::Bool(true))]);
        let error = reused.evaluate(&frame(&invalid), &mut state).unwrap_err();
        assert!(error.contains(&format!("({left}):")), "{error}");
        let error = original.evaluate(&frame(&invalid), &mut state).unwrap_err();
        assert!(error.contains(&format!("({amount}):")), "{error}");
    }

    let duplicate = expanded.nodes.last().unwrap().clone();
    expanded.nodes.push(duplicate);
    assert!(compile(&expanded, 0).is_err());
}

#[test]
fn canonicalization_preserves_input_order_and_independent_random_draws() {
    let mut graph = FunctionGraph::constant(Value::Float(0.75));
    let left = graph.output.unwrap();
    let right = graph.add_constant(Value::Float(0.25));
    graph.output = Some(graph.add("sub", &[left, right], None));
    let evaluate = |graph: &FunctionGraph| compile(graph, 0).unwrap().evaluate(&frame(&BTreeMap::new()), &mut EvaluationState::default()).unwrap();
    let difference = evaluate(&graph);
    graph.nodes.last_mut().unwrap().inputs.reverse();
    assert_ne!(evaluate(&graph), difference);

    let first = graph.add("rand", &[left], None);
    let second = graph.add("rand", &[left], None);
    graph.output = Some(graph.add("sub", &[first, first], None));
    let shared = evaluate(&graph);
    graph.nodes.last_mut().unwrap().inputs[1] = Some(second);
    assert_ne!(evaluate(&graph), shared);
}

#[test]
fn reordered_and_repeated_literal_bindings_share_only_equivalent_programs() {
    let graph = FunctionGraph::input("literal_amount", ValueType::Float);
    let first = compile_with_literal_inputs(&graph, 0, &["literal_amount".into(), "scale".into()]).unwrap();
    let reordered = compile_with_literal_inputs(&graph, 1, &["scale".into(), "literal_amount".into(), "scale".into()]).unwrap();
    let dynamic = compile_with_literal_inputs(&graph, 1, &["scale".into()]).unwrap();

    assert!(Arc::ptr_eq(&first.code, &reordered.code));
    assert!(reordered.output_is_literal());
    assert!(!dynamic.output_is_literal());
}

#[test]
fn literal_bindings_and_resolved_call_edits_invalidate_code() {
    let source = FunctionGraph::input("amount", ValueType::Float);
    assert!(!compile(&source, 0).unwrap().output_is_literal());
    assert!(compile_with_literal_inputs(&source, 0, &["amount".into()]).unwrap().output_is_literal());

    let mut graph = FunctionGraph::default();
    graph.output = Some(graph.add("instance", &[], None));
    let node = &mut graph.nodes[0];
    node.inputs = vec![None];
    node.instance = Some(GraphInstance {
        graph: "sample".into(),
        label: String::new(),
        package: String::new(),
        inputs: vec![GraphPort { identifier: "amount".into(), type_code: ValueType::Float as u32 }],
        outputs: vec![],
        defaults: BTreeMap::from([("amount".into(), Value::Float(0.25))]),
    });
    node.source = Some(Ok(Arc::new(source)));

    let eval = |graph: &FunctionGraph| compile(graph, 0).unwrap().evaluate(&frame(&BTreeMap::new()), &mut EvaluationState::default()).unwrap();
    assert_eq!(eval(&graph), Value::Float(0.25));
    graph.nodes[0].instance.as_mut().unwrap().defaults.insert("amount".into(), Value::Float(0.75));
    assert_eq!(eval(&graph), Value::Float(0.75));
    graph.nodes[0].source = Some(Ok(Arc::new(FunctionGraph::constant(Value::Float(0.125)))));
    assert_eq!(eval(&graph), Value::Float(0.125));
    graph.nodes[0].source = None;
    assert!(compile(&graph, 0).is_err());
}

#[test]
fn eviction_releases_code_after_last_borrower_and_skips_oversize_fills() {
    let key = |n| ProgramKey::function(&FunctionGraph::constant(Value::Float(n)), &[], None).unwrap();
    let mut cache = ProgramCache::new(1024);
    let value = Arc::new(());
    let weak = Arc::downgrade(&value);
    cache.insert(key(0.0), value, 512);
    cache.insert(key(0.5), Arc::new(()), 2048);
    let borrowed = cache.get(&key(0.0)).unwrap();
    cache.insert(key(-0.0), Arc::new(()), 512);

    assert!(cache.get(&key(0.0)).is_none());
    assert!(cache.get(&key(-0.0)).is_some());
    assert!(weak.upgrade().is_some());
    drop(borrowed);
    assert!(weak.upgrade().is_none());
}

#[test]
fn fixed_arithmetic_keeps_rebound_getters_and_reports_failing_operands() {
    let mut expression = FunctionGraph::input("gain", ValueType::Float);
    let gain = expression.output.unwrap();
    let a = expression.add_constant(Value::Float(2.0));
    let b = expression.add_constant(Value::Float(0.5));
    let product = expression.add("mul", &[a, b], None);
    expression.output = Some(expression.add("add", &[gain, product], None));
    let code = compile_with_literal_inputs(&expression, 0, &["gain".into()]).unwrap();
    for value in [-0.25, 0.75] {
        let inputs = BTreeMap::from([("gain".into(), Value::Float(value))]);

        assert_eq!(code.evaluate(&frame(&inputs), &mut EvaluationState::default()).unwrap(), Value::Float(value + 1.0));
    }
    let mut overflow = FunctionGraph::constant(Value::Int(i32::MAX));
    let a = overflow.output.unwrap();
    let one = overflow.add_constant(Value::Int(1));
    let add = overflow.add("add", &[a, one], None);
    overflow.output = Some(add);
    let program = compile(&overflow, 0).unwrap();
    let error = program.evaluate(&frame(&BTreeMap::new()), &mut EvaluationState::default()).unwrap_err();

    assert!(error.contains(&format!("({add})")) && error.contains("overflow"), "{error}");
}

#[test]
fn renumbered_random_graphs_share_code_and_keep_both_draws() {
    let mut a = FunctionGraph::constant(Value::Float(1.0));
    let unit = a.output.unwrap();
    let x = a.add("rand", &[unit], None);
    let y = a.add("rand", &[unit], None);
    a.output = Some(a.add("sub", &[x, y], None));
    let mut b = a.clone();
    for op in &mut b.nodes {
        op.id += 100;
        for input in op.inputs.iter_mut().flatten() {
            *input += 100;
        }
    }
    b.output = b.output.map(|id| id + 100);
    b.nodes.reverse();
    let original = compile(&a, 15).unwrap();
    let renamed = compile(&b, 15).unwrap();

    assert!(Arc::ptr_eq(&original.code, &renamed.code));

    let evaluate = |p: &crate::function::Program| p.evaluate(&frame(&BTreeMap::new()), &mut EvaluationState::default()).unwrap();

    assert_eq!(evaluate(&original), evaluate(&renamed));
    assert_ne!(evaluate(&renamed), Value::Float(0.0));
}
