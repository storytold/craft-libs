use super::*;

/// The declarations that a caller puts before a generated function
const HOST_WGSL: &str = "
@group(0) @binding(0) var<storage, read> parameters: array<vec4f>;
@group(0) @binding(2) var<storage, read> unorm16: array<f32>;
fn function_divide(numerator: f32, denominator: f32) -> f32 { return numerator / denominator; }
fn function_sqrt(value: f32) -> f32 { return sqrt(value); }
fn pixel_axis(value: f32, repeat: bool) -> f32 { return value; }
fn address(i: i32, extent: u32, repeat: bool) -> u32 { return 0u; }
fn axis(uv: f32, extent: u32, repeat: bool) -> vec3<u32> { return vec3<u32>(0u); }
fn pixel_filter(a: vec4f, b: vec4f, c: vec4f, d: vec4f, dx: u32, dy: u32) -> vec4f { return a; }
";

fn assert_valid(shader: &GpuFunction) {
    let source = format!("{HOST_WGSL}{}", shader.source);
    let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
    let mut validator = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default());
    if let Err(error) = validator.validate(&module) {
        panic!("{}", error.emit_to_string(&source));
    }
}

#[test]
fn every_lowering_generates_valid_wgsl_against_the_documented_declarations() {
    let variables = BTreeMap::from([("scale".into(), Value::Float(3.0))]);
    let context = |scope| EvaluationContext {
        scope,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[OutputFormat::U16],
        tile: true,
        variables: &variables,
    };

    // A sampled color divided by a variable: the samplers and the division of both processors
    let mut graph = FunctionGraph::input("scale", ValueType::Float);
    let scale = graph.output.unwrap();
    let uv = graph.add_constant(Value::Float2([0.25, 0.5]));
    let sample = graph.add("samplecol", &[uv], Some(Value::Int2([0, 1])));
    let red = graph.add("swizzle1", &[sample], Some(Value::Int(0)));
    graph.output = Some(graph.add("div", &[red, scale], None));
    for (scope, color) in [(FunctionScope::ValueProcessor, None), (FunctionScope::PixelProcessor, Some(false))] {
        assert_valid(&compile_gpu_function(&graph, 0, &[], &context(scope), &[Some(([8, 8], Kind::Color))], &BTreeMap::new(), color).unwrap());
    }

    // The square root and logarithm of a value processor
    let mut graph = FunctionGraph::input("scale", ValueType::Float);
    let root = graph.add("sqrt", &[graph.output.unwrap()], None);
    graph.output = Some(graph.add("log2", &[root], None));
    assert_valid(&compile_gpu_function(&graph, 0, &[], &context(FunctionScope::ValueProcessor), &[], &BTreeMap::new(), None).unwrap());

    // A random draw in a node parameter
    let mut graph = FunctionGraph::input("scale", ValueType::Float);
    let draw = graph.add("rand", &[graph.output.unwrap()], None);
    graph.output = Some(graph.add("cos", &[draw], None));
    assert_valid(&gpu_parameter(&super::super::compile(&graph, 0).unwrap(), &context(FunctionScope::Node)).unwrap());

    // The same draw on a grid of a quarter of the width uses a fixed shader
    let mut graph = FunctionGraph::input("$size", ValueType::Float2);
    let extent = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
    let spacing = graph.add_constant(Value::Float(2.0));
    let step = graph.add("div", &[spacing, extent], None);
    let unit = graph.add_constant(Value::Float(1.0));
    let draw = graph.add("rand", &[unit], None);
    let ratio = graph.add("div", &[draw, step], None);
    let cell = graph.add("floor", &[ratio], None);
    let offset = graph.add("mul", &[cell, step], None);
    graph.output = Some(graph.add("vector2", &[offset, offset], None));
    assert_valid(&gpu_offset::lower(&super::super::compile(&graph, 0).unwrap(), &context(FunctionScope::Node)).unwrap());
}

#[test]
fn scopes_without_shader_arithmetic_are_declined() {
    let mut graph = FunctionGraph::input("scale", ValueType::Float);
    let bias = graph.add_constant(Value::Float(0.5));
    graph.output = Some(graph.add("add", &[graph.output.unwrap(), bias], None));
    let variables = BTreeMap::from([("scale".into(), Value::Float(3.0))]);
    let lower = |scope, color| {
        let frame =
            EvaluationContext { scope, position: [0.0; 2], size: [8.0; 2], images: &[], image_formats: &[], tile: true, variables: &variables };
        compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), color)
    };

    for scope in [FunctionScope::Node, FunctionScope::ValueProcessor] {
        assert!(lower(scope, None).is_some());
        assert!(lower(scope, Some(false)).is_none());
    }
    // A seed adds the words of the numbers, and the shader would add the numbers
    for scope in [FunctionScope::RandomSeed, FunctionScope::FxMapRandomSeed, FunctionScope::FxMap] {
        assert!(lower(scope, None).is_none(), "{scope:?}");
    }
}

#[test]
fn device_buffers_that_cannot_hold_a_value_are_declined() {
    let lower = |graph: &FunctionGraph, resident: &BTreeMap<&str, (ValueType, f32)>, kind, format| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::new(),
        };
        compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], kind))], resident, None).is_some()
    };

    // The numbers of a vec4f cannot hold a Boolean, and a uniform can
    let mut graph = FunctionGraph::input("flag", ValueType::Boolean);
    let low = graph.add_constant(Value::Float(0.25));
    let high = graph.add_constant(Value::Float(0.75));
    graph.output = Some(graph.add("ifelse", &[graph.output.unwrap(), high, low], None));
    assert!(lower(&graph, &BTreeMap::new(), Kind::Gray, OutputFormat::U16));
    assert!(!lower(&graph, &BTreeMap::from([("flag", (ValueType::Boolean, 1.0))]), Kind::Gray, OutputFormat::U16));

    // The samplers read the levels of integer images
    let mut graph = FunctionGraph::constant(Value::Float2([0.5; 2]));
    graph.output = Some(graph.add("samplelum", &[graph.output.unwrap()], None));
    for kind in [Kind::Gray, Kind::Color] {
        for format in [OutputFormat::U8, OutputFormat::U16, OutputFormat::Inherit] {
            assert!(lower(&graph, &BTreeMap::new(), kind, format), "{kind:?} {format:?}");
        }
        for format in [OutputFormat::F16, OutputFormat::F32] {
            assert!(!lower(&graph, &BTreeMap::new(), kind, format), "{kind:?} {format:?}");
        }
    }
}

#[test]
fn resident_values_cannot_replace_system_variables() {
    let graph = FunctionGraph::input("$pos", ValueType::Float2);
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let lower = |resident: &BTreeMap<&str, (ValueType, f32)>| compile_gpu_function(&graph, 0, &[], &frame, &[], resident, Some(true));

    assert!(lower(&BTreeMap::new()).is_some());
    assert!(lower(&BTreeMap::from([("$pos", (ValueType::Float2, 1.0))])).is_none());
}

#[test]
fn resident_only_reads_count_as_graph_parameter_reads() {
    let graph = FunctionGraph::input("scale", ValueType::Float);
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let resident = BTreeMap::from([("scale", (ValueType::Float, 1.0))]);
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &resident, None).unwrap();
    assert!(shader.reads_graph_parameter);
}

#[test]
fn resident_bounds_must_be_nonnegative_numbers() {
    let graph = FunctionGraph::input("scale", ValueType::Float);
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let lower = |bound, unused| {
        let resident = BTreeMap::from([("scale", (ValueType::Float, bound)), ("unused", (ValueType::Float, unused))]);
        compile_gpu_function(&graph, 0, &[], &frame, &[], &resident, None)
    };

    assert!(lower(0.0, 0.0).is_some());
    assert!(lower(-1.0, 0.0).is_none());
    assert!(lower(0.0, f32::NAN).is_none());
}

#[test]
fn varying_pixel_division_puts_both_coefficient_tables_at_the_end() {
    use crate::function::{gpu_reciprocal_coefficients, gpu_square_root_coefficients};

    let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
    let position = graph.output.unwrap();
    let x = graph.add("swizzle1", &[position], Some(Value::Int(0)));
    let y = graph.add("swizzle1", &[position], Some(Value::Int(1)));
    let shift = graph.add_constant(Value::Float(0.25));
    let numerator = graph.add("add", &[x, shift], None);
    graph.output = Some(graph.add("div", &[numerator, y], None));
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.5; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let shader = compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), Some(false)).unwrap();
    assert_eq!(shader.uniforms.len(), 257);
    let bits: Vec<_> = shader.uniforms.last_chunk::<256>().unwrap().iter().map(|row| row.map(f32::to_bits)).collect();
    let expected: Vec<_> =
        gpu_reciprocal_coefficients().into_iter().chain(gpu_square_root_coefficients()).map(|[a, b, c]| [a as u32, b as u32, c as u32, 0]).collect();
    assert_eq!(bits, expected);
}

#[test]
fn sample_coordinates_must_fit_after_scaling_by_the_image_size() {
    let mut graph = FunctionGraph::input("uv", ValueType::Float2);
    graph.output = Some(graph.add("samplelum", &[graph.output.unwrap()], None));
    let coordinate = 2.0_f32.powi(114);
    let variables = BTreeMap::from([("uv".into(), Value::Float2([coordinate, 0.5]))]);
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[OutputFormat::U16],
        tile: true,
        variables: &variables,
    };
    let lower = |size| compile_gpu_function(&graph, 0, &[], &frame, &[Some((size, Kind::Gray))], &BTreeMap::new(), None);

    assert!(lower([8, 8]).is_some());
    assert!(lower([32768, 1]).is_none());
}

#[test]
fn cached_pixel_samples_check_the_signed_texel_range() {
    let mut graph = FunctionGraph::input("uv", ValueType::Float2);
    graph.output = Some(graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, 1]))));
    let lower = |x| {
        let frame = EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.5; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16],
            tile: true,
            variables: &BTreeMap::from([("uv".into(), Value::Float2([x, 0.5]))]),
        };
        compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), Some(false))
    };

    assert!(lower(0.5).is_some());
    assert!(lower(2.0_f32.powi(29)).is_none());
}

#[test]
fn fused_pixel_calls_reuse_code_and_recheck_linked_bodies_and_bindings() {
    use craft_material_document::{GraphInstance, GraphPort};

    let graph = |bias, numerator, argument: &str| {
        let mut unit = FunctionGraph::input(argument, ValueType::Float3);
        let vector = unit.output.unwrap();
        let squared = unit.add("dot", &[vector, vector], None);
        let length = unit.add("sqrt", &[squared], None);
        let gain = unit.add_constant(Value::Float(numerator));
        let ratio = unit.add("div", &[gain, length], None);
        unit.output = Some(unit.add("mulscalar", &[vector, ratio], None));

        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let scale = graph.add_constant(Value::Float(0.5));
        let position = graph.add("mulscalar", &[graph.output.unwrap(), scale], None);
        let offset = graph.add_constant(Value::Float2([bias; 2]));
        let uv = graph.add("add", &[position, offset], None);
        let sample = graph.add("samplecol", &[uv], Some(Value::Int2([0, 1])));
        let rgb = graph.add("swizzle3", &[sample], None);
        graph.output = Some(graph.add("instance", &[rgb], None));
        let node = graph.nodes.last_mut().unwrap();
        node.instance = Some(GraphInstance {
            graph: "Direction".into(),
            package: String::new(),
            label: String::new(),
            inputs: vec![GraphPort { identifier: argument.into(), type_code: ValueType::Float3 as u32 }],
            outputs: Vec::new(),
            defaults: BTreeMap::from([(argument.into(), Value::Float3([0.0; 3]))]),
        });
        node.source = Some(Ok(Arc::new(unit)));
        graph
    };
    let lower = |graph: &FunctionGraph, size, format| {
        let frame = EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::new(),
        };
        compile_gpu_function(graph, 0, &[], &frame, &[Some((size, Kind::Color))], &BTreeMap::new(), Some(true))
    };

    let first = lower(&graph(0.25, 1.0, "v"), [16, 8], OutputFormat::U16).unwrap();

    // An adapter may flush subnormal numbers itself, so its results cannot show that the source does
    assert!(first.source.contains("fma(value_flush2("), "a fused sum flushes its operands: {}", first.source);
    let flushes_vector = |line: &str| line.contains(" = value_flush3(r") && !line.contains('*');
    assert!(first.source.lines().any(flushes_vector), "a normalized vector is flushed first: {}", first.source);
    assert!(first.source.contains("function_sqrt(value_flush1(fma("), "every sum of the squares is flushed: {}", first.source);
    let flushes_first_product = |line: &str| {
        let product = line.split_once(", value_flush1(r").and_then(|(_, rest)| rest.split_once(".y * r"));
        product.is_some_and(|(vector, rest)| rest.starts_with(&format!("{vector}.y)")))
    };
    assert!(first.source.lines().any(flushes_first_product), "the first square is flushed before the sum: {}", first.source);
    let edited = lower(&graph(0.75, 1.0, "v"), [16, 8], OutputFormat::U16).unwrap();
    let before = COMPILES.with(std::cell::Cell::get);
    let restored = lower(&graph(0.25, 1.0, "v"), [32, 16], OutputFormat::U8).unwrap();

    assert_eq!(before, COMPILES.with(std::cell::Cell::get));
    assert_eq!(restored.source, first.source);
    assert!(edited.uniforms.iter().any(|v| v[..2] == [0.75; 2]));
    assert!(restored.uniforms.iter().any(|v| v[..2] == [0.25; 2]));
    assert!(restored.uniforms.iter().any(|v| v[..2] == [32.0, 16.0]));
    assert!(lower(&graph(0.25, 1.0, "v"), [32, 16], OutputFormat::F32).is_none());
    assert!(lower(&graph(0.25, 2.0, "v"), [32, 16], OutputFormat::U8).is_none());

    // The linked getter now reads the graph's physical size independently of the sampled RGB
    assert!(lower(&graph(0.25, 1.0, "$physicalsize"), [32, 16], OutputFormat::U8).is_none());
}

#[test]
fn gpu_lowering_declines_lossy_comparisons_even_after_caching() {
    let mut graph = FunctionGraph::input("amount", ValueType::Float);
    let amount = graph.output.unwrap();
    let half = graph.add_constant(Value::Float(0.5));
    let scaled = graph.add("mul", &[amount, half], None);
    let zero = graph.add_constant(Value::Float(0.0));
    let positive = graph.add("gt", &[scaled, zero], None);
    graph.output = Some(graph.add("ifelse", &[positive, half, zero], None));
    let lower = |scope, value, fixed: &[String]| {
        let frame = EvaluationContext {
            scope,
            position: [0.5; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::from([("amount".into(), Value::Float(value))]),
        };
        let color = (scope == FunctionScope::PixelProcessor).then_some(false);
        compile_gpu_function(&graph, 0, fixed, &frame, &[], &BTreeMap::new(), color)
    };

    for scope in [FunctionScope::Node, FunctionScope::ValueProcessor, FunctionScope::PixelProcessor] {
        assert!(lower(scope, 1.0, &[]).is_some());
        assert!(lower(scope, f32::NAN, &[]).is_none());
        assert!(lower(scope, f32::from_bits(1), &[]).is_none());

        // At runtime the product flushes to zero. A folded product stays positive
        assert!(lower(scope, f32::MIN_POSITIVE, &[]).is_some());
        assert!(lower(scope, f32::MIN_POSITIVE, &["amount".into()]).is_none(), "{scope:?}");
    }
}

#[test]
fn sampled_rounding_expands_magnitude_and_rejects_folded_underflow() {
    for (op, factor) in [("floor", -0.5), ("ceil", 0.5)] {
        let mut graph = FunctionGraph::constant(Value::Float2([0.5; 2]));
        let sample = graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, 1])));
        let scale = graph.add_constant(Value::Float(factor));
        let scaled = graph.add("mul", &[sample, scale], None);
        graph.output = Some(graph.add(op, &[scaled], None));
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16],
            tile: true,
            variables: &BTreeMap::new(),
        };
        let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None);

        let rounded = lower(&graph).unwrap();
        let expected = if op == "floor" { factor.floor() } else { factor.ceil() };
        assert!(rounded.magnitude >= expected.abs());

        let small = graph.add_constant(Value::Float(f32::MIN_POSITIVE));
        let product = graph.add("mul", &[small, scale], None);
        graph.output = Some(graph.add(op, &[product], None));
        assert!(lower(&graph).is_none());
    }
}

#[test]
fn literal_square_root_declines_a_subnormal_product() {
    let frame = EvaluationContext {
        scope: FunctionScope::ValueProcessor,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let lower = |value| {
        let mut graph = FunctionGraph::constant(Value::Float(value));
        let half = graph.add_constant(Value::Float(0.5));
        let product = graph.add("mul", &[graph.output.unwrap(), half], None);
        graph.output = Some(graph.add("sqrt", &[product], None));
        compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), None)
    };

    assert!(lower(4.0).is_some());
    assert!(lower(f32::MIN_POSITIVE).is_none());

    // A device buffer can hold a subnormal number, and only a literal square root keeps it
    let mut graph = FunctionGraph::input("x", ValueType::Float);
    graph.output = Some(graph.add("sqrt", &[graph.output.unwrap()], None));
    let resident = BTreeMap::from([("x", (ValueType::Float, 1.0))]);
    let lower = |literal: &[String]| compile_gpu_function(&graph, 0, literal, &frame, &[], &resident, None);
    assert!(lower(&[]).is_some());
    assert!(lower(&["x".into()]).is_none());
}

#[test]
fn a_fixed_node_color_has_the_same_flag_from_both_functions() {
    let frame = EvaluationContext {
        scope: FunctionScope::Node,
        position: [0.0; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let same = |mut graph: FunctionGraph| {
        graph.output = Some(graph.add("swizzle4", &[graph.output.unwrap()], Some(Value::Int4([0, 1, 2, 3]))));
        graph
    };
    let resident = BTreeMap::from([("tint", (ValueType::Float4, 1.0))]);
    let fixed = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[], &resident, None).unwrap().fixed_uniform_color;

    let graph = same(FunctionGraph::constant(Value::Float4([0.25, 0.5, 0.75, 1.0])));
    assert!(gpu_parameter(&crate::function::compile(&graph, 0).unwrap(), &frame).unwrap().fixed_uniform_color);
    assert!(fixed(&graph));
    assert!(!fixed(&same(FunctionGraph::input("tint", ValueType::Float4))));
}

#[test]
fn a_declared_type_that_differs_from_the_operation_is_declined() {
    let frame = EvaluationContext {
        scope: FunctionScope::PixelProcessor,
        position: [0.5; 2],
        size: [8.0; 2],
        images: &[],
        image_formats: &[OutputFormat::U16],
        tile: true,
        variables: &BTreeMap::new(),
    };
    let position = FunctionGraph::input("$pos", ValueType::Float2);
    let mut gray = position.clone();
    gray.output = Some(gray.add("samplelum", &[gray.output.unwrap()], None));
    let mut color = position.clone();
    color.output = Some(color.add("samplecol", &[color.output.unwrap()], None));

    for (mut graph, declared) in [(position, ValueType::Float), (gray, ValueType::Float4), (color, ValueType::Float)] {
        let lower = |graph: &FunctionGraph| compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], Kind::Color))], &BTreeMap::new(), Some(true));
        assert!(lower(&graph).is_some(), "{declared:?}");
        graph.nodes.last_mut().unwrap().type_code = declared as u32;
        assert!(lower(&graph).is_none(), "{declared:?}");
    }
}

#[test]
fn a_later_argument_fills_unused_lanes_without_overwriting_sampler_settings() {
    let mut graph = FunctionGraph::constant(Value::Float2([0.25, 0.5]));
    let sample = graph.add("samplelum", &[graph.output.unwrap()], None);
    graph.output = Some(sample);
    let lower = |graph: &FunctionGraph, divisor| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16],
            tile: true,
            variables: &BTreeMap::from([("scale".into(), Value::Float(divisor))]),
        };
        compile_gpu_function(graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray))], &BTreeMap::new(), None)
    };

    let original = lower(&graph, 1.0).unwrap();
    let divisor = graph.add("get_float1", &[], Some(Value::Text("scale".into())));
    graph.output = Some(graph.add("div", &[sample, divisor], None));
    let scaled = lower(&graph, 0.5).unwrap();

    assert_eq!(scaled.uniforms.len(), original.uniforms.len());
    assert_eq!(scaled.uniforms[1..], original.uniforms[1..]);
    assert!(scaled.magnitude > original.magnitude);
    assert!(lower(&graph, 0.0).is_none());
}

#[test]
fn cached_sampled_division_rechecks_every_denominator_component() {
    let mut graph = FunctionGraph::input("scale", ValueType::Float2);
    let scale = graph.output.unwrap();
    let uv = graph.add_constant(Value::Float2([0.5; 2]));
    let a = graph.add("samplelum", &[uv], Some(Value::Int2([0, 0])));
    let b = graph.add("samplelum", &[uv], Some(Value::Int2([1, 0])));
    let pair = graph.add("vector2", &[a, b], None);
    graph.output = Some(graph.add("div", &[pair, scale], None));
    let lower = |scale| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [8.0; 2],
            images: &[],
            image_formats: &[OutputFormat::U16; 2],
            tile: true,
            variables: &BTreeMap::from([("scale".into(), Value::Float2(scale))]),
        };
        compile_gpu_function(&graph, 0, &[], &frame, &[Some(([8, 8], Kind::Gray)); 2], &BTreeMap::new(), None)
    };

    let first = lower([7.0; 2]).unwrap();
    let smaller = lower([7.0, -0.5]).unwrap();

    assert_eq!(first.source, smaller.source);
    assert!(smaller.magnitude > first.magnitude);
    assert!(lower([7.0, 0.0]).is_none());
    assert!(lower([0.0, 7.0]).is_none());
}

#[test]
fn alternating_functions_reuse_source_with_current_image_and_value_bindings() {
    let mut graph = FunctionGraph::input("position", ValueType::Float2);
    let sample = graph.add("samplelum", &[graph.output.unwrap()], Some(Value::Int2([0, 1])));
    let gain = graph.add("get_float1", &[], Some(Value::Text("gain".into())));
    graph.output = Some(graph.add("mul", &[sample, gain], None));
    let cook = |size, kind, format, uv, gain| {
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [1.0; 2],
            images: &[],
            image_formats: &[format],
            tile: true,
            variables: &BTreeMap::from([("position".into(), Value::Float2(uv))]),
        };
        let resident = BTreeMap::from([("gain", (ValueType::Float, gain))]);
        compile_gpu_function(&graph, 0, &[], &frame, &[Some((size, kind))], &resident, None)
    };

    let first = cook([8, 4], Kind::Gray, OutputFormat::U8, [0.25; 2], 0.25).unwrap();
    let alternate = cook([8, 4], Kind::Color, OutputFormat::U8, [0.25; 2], 0.25).unwrap();
    assert_ne!(first.source, alternate.source);
    let before = COMPILES.with(std::cell::Cell::get);
    let next = cook([16, 8], Kind::Gray, OutputFormat::U16, [0.5; 2], 0.5).unwrap();

    assert_eq!(before, COMPILES.with(std::cell::Cell::get));
    assert_eq!(next.source, first.source);
    assert!(next.bindings == first.bindings);
    assert!(next.magnitude > first.magnitude);
    assert!(next.uniforms.iter().any(|v| v[..2] == [16.0, 8.0]));
    assert!(next.uniforms.iter().any(|v| v[..2] == [0.5; 2]));
    assert!(next.uniforms.iter().any(|v| v[0] == 65535.0));
    assert!(cook([17, 8], Kind::Gray, OutputFormat::U8, [0.5; 2], 0.5).is_none());
    assert!(cook([16, 8], Kind::Gray, OutputFormat::U8, [f32::MAX; 2], 0.5).is_none());
    assert!(cook([16, 8], Kind::Gray, OutputFormat::U8, [0.5; 2], f32::MAX).is_none());
}

#[test]
fn renamed_parameters_share_code_but_rebind_values_in_each_scope() {
    for scope in [FunctionScope::Node, FunctionScope::ValueProcessor, FunctionScope::PixelProcessor] {
        let lower = |name: &str, value| {
            let mut graph = FunctionGraph::input(name, ValueType::Float);
            let bias = graph.add_constant(Value::Float(0.125));
            graph.output = Some(graph.add("add", &[graph.output.unwrap(), bias], None));
            let frame = EvaluationContext {
                scope,
                position: [0.0; 2],
                size: [16.0; 2],
                images: &[],
                image_formats: &[],
                tile: true,
                variables: &BTreeMap::from([(name.into(), Value::Float(value))]),
            };
            if scope == FunctionScope::Node {
                gpu_parameter(&super::super::compile(&graph, 0).unwrap(), &frame)
            } else {
                let color = (scope == FunctionScope::PixelProcessor).then_some(false);
                compile_gpu_function(&graph, 0, &[], &frame, &[], &BTreeMap::new(), color)
            }
        };
        let first = lower("left", 0.25).unwrap();
        let second = lower("right", 0.75).unwrap();

        assert!(Arc::ptr_eq(&first.source, &second.source), "{scope:?}");
        assert_ne!(first.uniforms, second.uniforms);
        assert!(second.magnitude > first.magnitude);
        assert!(lower("third", f32::INFINITY).is_none());
    }
}

#[test]
fn resident_values_rebind_by_first_use_and_preserve_distinct_ports() {
    let lower = |left: &str, right: &str| {
        let mut graph = FunctionGraph::input(left, ValueType::Float);
        let other = graph.add("get_float1", &[], Some(Value::Text(right.into())));
        graph.output = Some(graph.add("sub", &[graph.output.unwrap(), other], None));
        let frame = EvaluationContext {
            scope: FunctionScope::ValueProcessor,
            position: [0.0; 2],
            size: [16.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::new(),
        };
        let resident = BTreeMap::from([(left, (ValueType::Float, 1.0)), (right, (ValueType::Float, 0.75))]);
        compile_gpu_function(&graph, 0, &[], &frame, &[], &resident, None).unwrap()
    };

    let first = lower("a", "b");
    let reverse = lower("y", "x");
    let shared = lower("a", "a");

    assert!(Arc::ptr_eq(&first.source, &reverse.source));
    assert!(reverse.bindings == ["y", "x"].map(|name| GpuFunctionBinding::Value(name.into())));
    assert!(shared.bindings.len() < reverse.bindings.len());
    assert_ne!(shared.source, reverse.source);
}
