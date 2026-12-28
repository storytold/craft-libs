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

This crate has no image nodes or pattern nodes, and it does not run shaders.

## Shaders

Three functions turn a function graph into WGSL. Each returns `None` when an operation, a value or an image
format has no shader that matches the CPU. Evaluate such a graph with `Program` instead. In a value processor
or a node parameter, a product of `lerp` or `dot` below the smallest normal `f32` is 0 in the shader, and
`Program` keeps it. In a pixel processor, a comparison of a value divided by zero can also differ.

- `function::compile_gpu_function` compiles the function of a pixel processor, a value processor or a node parameter.
- `function::gpu_parameter` does the same for a `Program` that computes a node's parameter.
- `function::compile_pixel_shader` compiles a gray pixel function whose position-dependent operations are swizzles,
  comparisons, Boolean operations and choices. It evaluates the arithmetic that does not depend on the position on
  the CPU, passes the results as uniforms, and returns `None` for an operation it cannot evaluate.
  Its source declares `evaluate_pixel` and needs only `parameters` from the caller.

A `GpuFunction` declares `evaluate_function`. The caller puts these declarations before its source and adds
an entry point:

- `@group(0) @binding(0) var<storage, read> parameters: array<vec4f>`: one row for the caller, then
  `GpuFunction::uniforms`.
- `unorm16: array<f32>`, for a function that reads an image: 65,536 entries, `n / 65535.0` at `n`.
- The buffers of `GpuFunction::bindings`, which start at binding 3. The source declares them itself.
- For the pixels of an image, `function_divide` and `function_sqrt`, which match the CPU's division and
  square root. A function that uses them has the rows of `gpu_reciprocal_coefficients` and
  `gpu_square_root_coefficients` as the last 256 rows of its uniforms, as integers in the bits of the floats.
- For a pixel function that reads an image, `pixel_axis`, `address`, `axis` and `pixel_filter`, which match
  the CPU's texture addresses and its 8-bit filter weights.

```wgsl
fn function_divide(numerator: f32, denominator: f32) -> f32
fn function_sqrt(value: f32) -> f32
fn pixel_axis(value: f32, repeat: bool) -> f32
fn address(i: i32, extent: u32, repeat: bool) -> u32
fn axis(uv: f32, extent: u32, repeat: bool) -> vec3<u32>
fn pixel_filter(a: vec4f, b: vec4f, c: vec4f, d: vec4f, dx: u32, dy: u32) -> vec4f
```

`pixel_axis` replaces a coordinate that is not finite. `address` wraps or clamps a texel index. `axis` returns
the two texel indices and the weight of the second one in 256ths. `pixel_filter` blends four texels with those
weights.

## Example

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
