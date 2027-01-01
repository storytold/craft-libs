# craft-material-nodes

Evaluates the function graphs of a `craft-material-document` material on the CPU, and samples and
resizes the images they read.

- `function::compile` checks a `FunctionGraph` and turns it into a `Program`. It returns an error for a
  cycle, a missing node, an unknown operation, a call input of the wrong type, or more than 131,072
  instructions from repeated calls to the same graphs. A 16 MiB cache keeps recent programs that fit.
- `Program::evaluate` runs a program for one `EvaluationContext`: the position, the output size, the
  input images and the variables. A program stops with an error when it exceeds its step budget.
- `function::compile_pixel` and `Program::evaluate_image_pixel` do the same for the pixels of an image.
  Compile again when the tiling changes.
- `FunctionScope` names the caller. It decides which system variables a function can read, how random
  numbers are drawn, and how each operation rounds.
- `function::resolve_instances` links calls to the function graphs of a package and its dependencies.
  Graphs that call each other get an error at the call that closes the cycle, and the work spent on
  them is limited.
- `function::FUNCTIONS`, `node_types` and `warnings` describe the operations, the type of each node,
  and what an editor should tell the user about an unfinished graph.
- `resize_bound_image`, `resize_connected_image` and `resize_input_level` resize an image, and
  `sample_uniform` reads one filtered value from it. `output_precision::apply` rounds an image to an
  8-bit, 16-bit or half-float format.

This crate has no image nodes or pattern nodes, and it does not generate shaders.

```rust
use craft_material_document::{FunctionGraph, Value, ValueType};
use craft_material_nodes::function::{EvaluationContext, EvaluationState, FunctionScope, compile};
use std::collections::BTreeMap;

fn main() -> Result<(), String> {
    let mut graph = FunctionGraph::input("gain", ValueType::Float);
    let gain = graph.output.ok_or("the graph has no input")?;
    let two = graph.add_constant(Value::Float(2.0));
    graph.output = Some(graph.add("mul", &[gain, two], None));

    let program = compile(&graph, 0)?;
    let variables = BTreeMap::from([("gain".to_string(), Value::Float(0.75))]);
    let context = EvaluationContext {
        scope: FunctionScope::Node,
        position: [0.5; 2],
        size: [256.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &variables,
    };
    assert_eq!(program.evaluate(&context, &mut EvaluationState::default())?, Value::Float(1.5));
    Ok(())
}
```

Moved from MaterialCraft's `crates/nodes`.
