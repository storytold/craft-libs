use super::{EvaluationContext, EvaluationState, compile, definition};
use craft_material_document::{FunctionGraph, Value};

#[test]
fn unconnected_typed_operations_use_their_operand_types() {
    for (operation, expected) in [
        ("vector3", Value::Float3([0.0; 3])),
        ("vector4", Value::Float4([0.0; 4])),
        ("ivector2", Value::Int2([0; 2])),
        ("ivector3", Value::Int3([0; 3])),
        ("ivector4", Value::Int4([0; 4])),
        ("iswizzle1", Value::Int(0)),
        ("iswizzle4", Value::Int4([0; 4])),
        ("tofloat", Value::Float(0.0)),
        ("tofloat2", Value::Float2([0.0; 2])),
        ("tofloat3", Value::Float3([0.0; 3])),
        ("tofloat4", Value::Float4([0.0; 4])),
        ("toint2", Value::Int2([0; 2])),
        ("toint3", Value::Int3([0; 3])),
        ("toint4", Value::Int4([0; 4])),
        ("and", Value::Bool(false)),
        ("or", Value::Bool(false)),
        ("not", Value::Bool(true)),
        ("atan2", Value::Float(0.0)),
        ("samplelum", Value::Float(0.0)),
        ("samplecol", Value::Float4([0.0; 4])),
    ] {
        let mut graph = FunctionGraph::default();
        let id = graph.add(operation, &[], None);
        graph.nodes.first_mut().unwrap().inputs.resize(definition(operation).unwrap().inputs.len(), None);
        graph.output = Some(id);
        let variables = Default::default();
        let context = EvaluationContext {
            image_formats: &[],
            scope: Default::default(),
            position: [0.5; 2],
            size: [16.0; 2],
            images: &[],
            tile: true,
            variables: &variables,
        };

        let value = compile(&graph, 0).unwrap().evaluate(&context, &mut EvaluationState::default());

        assert_eq!(value, Ok(expected), "{operation}");
    }
}

#[test]
fn vector_constructors_place_a_single_connected_operand_in_the_leading_lanes() {
    for (operation, input, expected) in [
        ("vector2", Value::Float(-0.375), Value::Float2([-0.375, 0.0])),
        ("vector3", Value::Float2([0.25, 0.75]), Value::Float3([0.25, 0.75, 0.0])),
        ("vector4", Value::Float2([0.25, 0.75]), Value::Float4([0.25, 0.75, 0.0, 0.0])),
        ("vector4", Value::Float3([0.375, -0.6875, 0.25]), Value::Float4([0.375, -0.6875, 0.25, 0.0])),
        ("ivector2", Value::Int(-23), Value::Int2([-23, 0])),
        ("ivector3", Value::Int(17), Value::Int3([17, 0, 0])),
        ("ivector4", Value::Int(7), Value::Int4([7, 0, 0, 0])),
        ("ivector4", Value::Int2([17, -23]), Value::Int4([17, -23, 0, 0])),
    ] {
        let mut graph = FunctionGraph::default();
        let source = graph.add_constant(input);
        graph.output = Some(graph.add(operation, &[], None));
        let variables = Default::default();
        let context = EvaluationContext {
            image_formats: &[],
            scope: Default::default(),
            position: [0.5; 2],
            size: [16.0; 2],
            images: &[],
            tile: true,
            variables: &variables,
        };

        for inputs in [[None, Some(source)], [Some(source), None]] {
            graph.nodes.last_mut().unwrap().inputs = inputs.to_vec();
            let value = compile(&graph, 0).unwrap().evaluate(&context, &mut EvaluationState::default()).unwrap();
            assert_eq!(value, expected, "{operation} {inputs:?}");
        }
    }
}

/// The node's reported type and value, with `None` for an open input. The compiler has to report the same type.
fn partial(operation: &str, inputs: &[Option<Value>], declared: u32, setting: Option<Value>) -> (u32, Result<Value, String>) {
    let mut graph = FunctionGraph::default();
    let inputs: Vec<_> = inputs.iter().map(|value| value.clone().map(|value| graph.add_constant(value))).collect();
    let id = graph.add(operation, &[], setting);
    let node = graph.nodes.last_mut().unwrap();
    node.inputs = inputs;
    node.type_code = declared;
    graph.output = Some(id);
    let variables = Default::default();
    let context = EvaluationContext {
        image_formats: &[],
        scope: Default::default(),
        position: [0.5; 2],
        size: [16.0; 2],
        images: &[],
        tile: true,
        variables: &variables,
    };
    let program = compile(&graph, 0).unwrap();
    let reported = super::node_types(&graph).unwrap()[&id];
    assert_eq!(program.node_type(id), Some(reported), "{operation}");
    (reported, program.evaluate(&context, &mut EvaluationState::default()))
}

#[test]
fn an_open_value_does_not_take_the_type_of_a_factor_or_a_discarded_input() {
    let float = Some(Value::Float(0.5));
    let pair = Some(Value::Float2([2.0, 4.0]));
    for (operation, inputs, setting, expected) in [
        ("mulscalar", vec![None, float.clone()], None, [0.0; 2]),
        ("lerp", vec![None, None, float.clone()], None, [0.0; 2]),
        ("lerp", vec![None, pair.clone(), float.clone()], None, [1.0, 2.0]),
        ("lerp", vec![pair.clone(), pair, None], None, [2.0, 4.0]),
        ("sequence", vec![Some(Value::Int(3)), None], None, [0.0; 2]),
        ("while", vec![Some(Value::Int(3)), None, None], Some(Value::Int(2)), [0.0; 2]),
    ] {
        assert_eq!(partial(operation, &inputs, 512, setting), (512, Ok(Value::Float2(expected))), "{operation} {inputs:?}");
    }
}

#[test]
fn node_types_reports_the_compiled_type_of_a_partially_connected_node() {
    let integer = Some(Value::Int(5));
    for (operation, inputs, expected) in [
        ("ifelse", vec![Some(Value::Bool(false)), None, integer.clone()], 5),
        ("add", vec![None, integer.clone()], 5),
        ("min", vec![None, integer], 0),
    ] {
        assert_eq!(partial(operation, &inputs, 0, None), (16, Ok(Value::Int(expected))), "{operation}");
    }
    let factor = Some(Value::Float2([0.5; 2]));
    assert_eq!(partial("lerp", &[None, None, factor], 0, None), (512, Ok(Value::Float2([0.0; 2]))), "a vector factor sets the width");
}

#[test]
fn partially_connected_dot_uses_the_connected_vector_width() {
    for vector in [Value::Float3([1.0, 2.0, 3.0]), Value::Float4([1.0, 2.0, 3.0, 4.0])] {
        for connected_slot in 0..2 {
            let mut graph = FunctionGraph::default();
            let source = graph.add_constant(vector.clone());
            let dot = graph.add("dot", &[], None);
            graph.nodes.last_mut().unwrap().inputs = if connected_slot == 0 { vec![Some(source), None] } else { vec![None, Some(source)] };
            graph.output = Some(dot);
            let variables = Default::default();
            let context = EvaluationContext {
                image_formats: &[],
                scope: Default::default(),
                position: [0.5; 2],
                size: [16.0; 2],
                images: &[],
                tile: true,
                variables: &variables,
            };

            assert_eq!(compile(&graph, 0).unwrap().evaluate(&context, &mut EvaluationState::default()), Ok(Value::Float(0.0)));
        }
    }
}
