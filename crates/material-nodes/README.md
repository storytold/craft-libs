# craft-material-nodes

Evaluates the atomic image nodes, the pattern graphs and the function graphs of a `craft-material-document`
material on the CPU, and samples and resizes the images they read.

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

This crate does not evaluate a whole material graph, and it does not run shaders.

## Image nodes

- `catalog` lists the 29 nodes with their ports, parameters, ranges and defaults, and `find` returns one by its id:
  `bitmap`, `blend`, `blur`, `channels_shuffle`, `curve`, `directional_blur`, `directional_warp`, `distance`, `dot`,
  `emboss`, `fx_map`, `gradient_dynamic`, `gradient_map`, `grayscale_conversion`, `hsl`, `input_color`,
  `input_grayscale`, `input_value`, `levels`, `normal`, `output`, `pixel_processor`, `sharpen`, `svg`, `text`,
  `transformation`, `uniform`, `value_processor` and `warp`.
- `resolve_params` fills in the defaults and ignores unknown names. It also ignores values of another type, except that
  the `default` parameter of `input_value` accepts the variants recognized by `craft_material_document::ValueType::of`:
  `Bool`, `Int`, `Enum`, `Int2`, `Int3`, `Int4`, `Float`, `Float2`, `Float3`, `Float4`, `Color` and `Text`.
  `grayscale_conversion` accepts its older `weights` parameter. It limits most numbers to hard limits that are wider
  than the slider range in the catalog, and replaces a number that is not finite with the default, or with 0 in a color.
  A few parameters, such as the `matrix` of `transformation`, have no limits.
- `NodeDefinition::cook` evaluates a node for one `CookContext`: the output size and format, the seed, the tiling, the
  input images, the parameters and the variables of the graph. It returns floats. Pass each image to
  `output_precision::apply` to store it in the output format.
- `value_processor` and `input_value` give values rather than images, and their `cook` returns an error. Evaluate the
  function of a value processor with `function::compile`.
- `CookContext::resource` decodes the bitmaps and SVG files of a package. This crate reads no files.
- `atomic::text_with_font` draws a `text` node with the bytes of its font. The `cook` of a `text` node knows only the
  built-in stroke font and returns an error for another font name. Text without a font draws the background.

```rust
use craft_material_document::{OutputFormat, Value};
use craft_material_nodes::{CookContext, find, output_precision, resolve_params};
use craft_texture::Image;
use std::collections::BTreeMap;

fn main() -> Result<(), String> {
    let blur = find("blur").ok_or("unknown node")?;
    let params = resolve_params(blur, &BTreeMap::from([("intensity".to_string(), Value::Float(4.0))]));
    let inputs = [Some(Image::gray(64, 64, |x, _| if x < 32 { 0.0 } else { 1.0 }))];
    let context = CookContext {
        w: 64,
        h: 64,
        seed: 0,
        format: OutputFormat::U16,
        input_formats: &[OutputFormat::F32],
        tile: false,
        inputs: &inputs,
        params: &params,
        resource: &|_| None,
        vars: &BTreeMap::new(),
    };
    let image = (blur.cook)(&context)?.remove(0);
    let stored = output_precision::apply(image, context.format);
    assert!((0.1..0.9).contains(&stored.get_gray(32, 32, false)));
    Ok(())
}
```

An app that has a device implements `atomic::BlurExecutor` and `atomic::MaterialPlane`. `atomic::MaterialPass::execute`
turns a node into the passes that the executor runs, and returns `None` for a node, a format or a size that needs the
CPU. `atomic::MaterialImage` keeps the result on the device until something on the CPU reads it. When an input needs a
resize and a side is not a power of two, the executor gets a `pattern::GpuRaster` without stamps, and `next_filter_size`
gives the sizes to resize it through.

## Pattern graphs

The `fx_map` node draws the `PatternGraph` in its `pattern` parameter. The graph visits its nodes from the root:

- A `Quadrant` visits up to four children, each in one quarter of its square. The default `patterntype` is 0 and
  draws no stamp. Types 2 to 18 draw shapes. Types 1 and 256 to 511 draw input images.
- An `Iterate` visits its first child once and its second child `numberadded` times.
- A `Switch` visits one of its two children.
- A `Dot` visits its child.

`pattern::definitions` lists the parameters of the pattern nodes. A parameter can be a function, which runs for each
visit and can read `$pos`, `$number`, `$depth` and `$depthpow2`, draw random numbers, sample the input images and set
variables for the nodes below it. A fixed image selector draws nothing if its slot is unconnected. A runtime image
selector uses the first connected slot at or above its requested index. If the request is above all connected slots,
it uses the last connected slot. If no slots are connected, it draws nothing.

A graph that visits too many nodes, or whose stamps cover too many pixels, gives an error.

`NodeDefinition::cook` draws the node on the CPU. These functions of `pattern` do more:

- `cook_with_base_level_inputs`, `cook_with_bound_properties` and `cook_with_image_dependencies` take facts about the
  inputs that the images do not hold, such as whether an input has smaller filter levels.
- `cook_with_executor` places the stamps on the CPU and draws them with `BlurExecutor::fx_map`.
- `cook_with_material_inputs` also places the stamps on the device, with `BlurExecutor::fx_map_traversal`, or places and
  draws them in one step with `BlurExecutor::fx_map_resident`. The CPU does what the device returns `None` for, unless
  `BlurExecutor::require_fx_map_gpu` returns `true`.

The last two take a flag that cancels the cook. A canceled cook returns the error `cook canceled`.

The functions of a pattern graph differ between the device and the CPU in two cases. A product of `dot` below the
smallest normal `f32` is 0 on the device, and the CPU keeps it. The limit of 100,000 counts the passes of loops on the
device and every operation on the CPU, so the device can finish a function with a long loop that is an error on the CPU.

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
