//! Device evaluation of grid-aligned offsets. Match the resolved expressions,
//! including any linked parity test, before choosing a fixed shader.
use super::{EvaluationContext, FunctionScope, GpuFunction, Program, Value, ValueType};
use crate::{
    function::{ProgramCode, SystemVariable},
    random::FunctionRandom,
};

pub(super) fn lower(program: &Program, frame: &EvaluationContext<'_>) -> Option<GpuFunction> {
    if frame.scope != FunctionScope::Node {
        return None;
    }

    let [x, y] = operands(program, program.output, "vector2")?;
    use std::sync::{Arc, LazyLock};
    static HALF: LazyLock<Arc<str>> = LazyLock::new(|| [include_str!("value_sampler.wgsl"), HALF_STEP].concat().into());
    static GRID: LazyLock<Arc<str>> = LazyLock::new(|| [include_str!("value_sampler.wgsl"), RANDOM_GRID].concat().into());

    let (source, uniforms, magnitude) = if x == y && operands::<2>(program, x, "div").is_some() {
        let value = half_step(program, frame, x)?;
        (HALF.clone(), vec![[value, 0.0, 0.0, 0.0]], 0.5)
    } else {
        let Value::Float2(size) = SystemVariable::Size.resolve(frame).ok()?? else { return None };

        // Node evaluation visits vector operands left to right regardless of register numbering
        let (first, x_axis, x_bound) = grid_axis(program, x, size)?;
        let (second, y_axis, y_bound) = grid_axis(program, y, size)?;
        let seed = frame.variables.get("$randomseed").and_then(Value::as_i32).map_or(program.seed, |value| value as u32);
        let [multiplier, increment, _] = FunctionRandom::uniform(seed).parameters();

        // Every word of the uniform stream fits exactly in the binary32 significand
        let stream = [(seed & 0x00ff_ffff) as f32, multiplier as f32, increment as f32, f32::from(first == second)];
        (GRID.clone(), vec![stream, x_axis, y_axis], x_bound.max(y_bound))
    };

    Some(GpuFunction {
        source,
        uniforms,
        bindings: Vec::new(),
        kind: ValueType::Float2,
        magnitude,
        fixed_uniform_color: false,
        reads_graph_parameter: program.reads_graph_parameter(frame.variables),
    })
}

fn operands<const N: usize>(code: &ProgramCode, index: usize, id: &str) -> Option<[usize; N]> {
    let op = code.instructions.get(index)?;
    let kind = match id {
        "vector2" | "get_float2" => ValueType::Float2,
        "get_integer1" => ValueType::Integer,
        "instance" | "gt" => ValueType::Boolean,
        _ => ValueType::Float,
    };
    if op.definition.id != id || op.type_code != kind as u32 || op.call.is_some() != (id == "instance") {
        return None;
    }

    op.inputs.as_slice().try_into().ok()
}

fn constant(code: &ProgramCode, index: usize) -> Option<f32> {
    operands::<0>(code, index, "const_float1")?;
    let Some(Value::Float(value)) = code.instructions.get(index)?.value else { return None };
    Some(value)
}

// ((integer + 1) mod 2) / 2 places an even number of tiles half a cell off center
fn half_step(code: &ProgramCode, frame: &EvaluationContext<'_>, index: usize) -> Option<f32> {
    let [remainder, divisor] = operands(code, index, "div")?;
    let [sum, modulus] = operands(code, remainder, "mod")?;
    let [left, right] = operands(code, sum, "add")?;
    let (cast, bias) = if constant(code, left).is_some() { (right, left) } else { (left, right) };
    let [input] = operands(code, cast, "tofloat")?;
    operands::<0>(code, input, "get_integer1")?;
    if constant(code, divisor)? != 2.0 || constant(code, modulus)? != 2.0 || constant(code, bias)? != 1.0 {
        return None;
    }

    let Some(Value::Text(name)) = &code.instructions.get(input)?.value else { return None };
    let input = frame.variable(name, &Default::default()).ok()??;
    let Value::Int(value) = super::value_type::canonical(input).ok()? else { return None };

    // Both the signed runtime cast and the unsigned literal cast must preserve the increment
    (0..1 << f32::MANTISSA_DIGITS).contains(&value).then_some(value as f32)
}

fn exponent(value: f32) -> Option<i32> {
    const FRACTION_BITS: u32 = f32::MANTISSA_DIGITS - 1;
    if !value.is_normal() || value.is_sign_negative() || value.to_bits().trailing_zeros() < FRACTION_BITS {
        return None;
    }

    Some((value.to_bits() >> FRACTION_BITS) as i32 - (f32::MAX_EXP - 1))
}

fn grid_axis(code: &ProgramCode, index: usize, size: [f32; 2]) -> Option<(usize, [f32; 4], f32)> {
    let [quantized, step] = operands(code, index, "mul")?;
    let (cell, even) = if let Some([test, next, cell]) = operands(code, quantized, "ifelse") {
        let [argument] = operands(code, test, "instance")?;
        let [base, one] = operands(code, next, "add")?;
        if argument != cell || base != cell || constant(code, one)? != 1.0 || !parity_test(code, test)? {
            return None;
        }

        (cell, true)
    } else {
        (quantized, false)
    };
    let [ratio] = operands(code, cell, "floor")?;
    let [random, denominator] = operands(code, ratio, "div")?;
    let [range] = operands(code, random, "rand")?;
    if denominator != step || constant(code, range)? != 1.0 {
        return None;
    }

    let [spacing, extent] = operands(code, step, "div")?;
    let [dimensions] = operands(code, extent, "swizzle1")?;
    operands::<0>(code, dimensions, "get_float2")?;
    if !matches!(&code.instructions.get(dimensions)?.value, Some(Value::Text(name)) if name == "$size") {
        return None;
    }

    let Some(Value::Int(axis)) = code.instructions.get(extent)?.value else { return None };
    let extent = exponent(*size.get(usize::try_from(axis).ok()?)?)?;
    let (a, b) = if let Some([a, b]) = operands(code, spacing, "mul") {
        (exponent(constant(code, a)?)?, exponent(constant(code, b)?)?)
    } else {
        (exponent(constant(code, spacing)?)?, 0)
    };

    // Powers of two make division and reciprocal multiplication identical
    // Keep the cell index small enough for its half-integer parity test
    let normal = (f32::MIN_EXP - 1)..f32::MAX_EXP;
    let step = a + b - extent;
    if !normal.contains(&(a + b)) || !normal.contains(&step) || step < 1 - f32::MANTISSA_DIGITS as i32 {
        return None;
    }

    // At most one extra cell can be selected, and unit draws never reach the upper edge
    let bound = 2.0_f32.powi(step.max(0));
    Some((random, [a as f32, b as f32, extent as f32, f32::from(even)], bound))
}

fn parity_test(code: &ProgramCode, test: usize) -> Option<bool> {
    let call = code.instructions.get(test)?.call.as_ref()?;
    let [name] = call.inputs.as_slice() else { return None };
    if call.exports || SystemVariable::named(name).is_some() {
        return None;
    }

    let body = &call.program;

    // For integral n, the fractional part of (2n + 1) / 4 distinguishes even and odd cells
    let [half, fraction] = operands(body, body.output, "gt")?;
    let [value, whole] = operands(body, fraction, "sub")?;
    let [rounded] = operands(body, whole, "floor")?;
    let [sum, quarter] = operands(body, value, "mul")?;
    let [double, one] = operands(body, sum, "add")?;
    let [left, right] = operands(body, double, "add")?;
    operands::<0>(body, left, "get_float1")?;
    Some(
        rounded == value
            && left == right
            && constant(body, half)? == 0.5
            && constant(body, quarter)? == 0.25
            && constant(body, one)? == 1.0
            && matches!(&body.instructions.get(left)?.value, Some(Value::Text(input)) if input == name),
    )
}

const HALF_STEP: &str = r#"
fn evaluate_function(pos: vec2f) -> vec4f {
    let shifted = u32(parameters[1].x) + 1u;
    return vec4f(vec2f(f32(shifted & 1u) * 0.5), 0.0, 0.0);
}
"#;

const RANDOM_GRID: &str = r#"
fn evaluate_function(pos: vec2f) -> vec4f {
    let stream = vec4u(parameters[1]);
    let x = vec4i(parameters[2]);
    let y = vec4i(parameters[3]);
    let first = (stream.x * stream.y + stream.z) & 0xffffffu;
    let second = select((first * stream.y + stream.z) & 0xffffffu, first, stream.w != 0u);
    let random = vec2f(f32(first), f32(second)) * (1.0 / 16777216.0);
    let step_exponent = vec2i(x.x + x.y - x.z, y.x + y.y - y.z);
    let cell = vec2u(floor(ldexp(random, -step_exponent)));
    let bump = (vec2u(1u) - (cell & vec2u(1u))) * vec2u(vec2i(x.w, y.w));
    return vec4f(ldexp(vec2f(cell + bump), step_exponent), 0.0, 0.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::function::compile;
    use craft_material_document::FunctionGraph;

    #[test]
    fn half_step_keeps_the_integer_in_its_uniform() {
        let mut graph = FunctionGraph::input("tiles", ValueType::Integer);
        let tiles = graph.add("tofloat", &[graph.output.unwrap()], None);
        let one = graph.add_constant(Value::Float(1.0));
        let two = graph.add_constant(Value::Float(2.0));
        let sum = graph.add("add", &[tiles, one], None);
        let parity = graph.add("mod", &[sum, two], None);
        let offset = graph.add("div", &[parity, two], None);
        graph.output = Some(graph.add("vector2", &[offset, offset], None));
        let program = compile(&graph, 0).unwrap();
        let uniforms = |tiles| {
            let frame = EvaluationContext {
                scope: FunctionScope::Node,
                position: [0.5; 2],
                size: [8.0; 2],
                images: &[],
                image_formats: &[],
                tile: true,
                variables: &std::collections::BTreeMap::from([("tiles".into(), Value::Int(tiles))]),
            };
            lower(&program, &frame).map(|shader| shader.uniforms)
        };

        for tiles in [4, 5] {
            assert_eq!(uniforms(tiles).unwrap(), [[tiles as f32, 0.0, 0.0, 0.0]]);
        }
        assert!(uniforms(1 << 24).is_none());
    }

    #[test]
    fn a_changed_quantizer_cannot_reuse_a_random_grid_shader() {
        let mut graph = FunctionGraph::input("$size", ValueType::Float2);
        let extent = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
        let unit = graph.add_constant(Value::Float(1.0));
        let step = graph.add("div", &[unit, extent], None);
        let draw = graph.add("rand", &[unit], None);
        let ratio = graph.add("div", &[draw, step], None);
        let cell = graph.add("floor", &[ratio], None);
        let offset = graph.add("mul", &[cell, step], None);
        graph.output = Some(graph.add("vector2", &[offset, offset], None));
        let frame = EvaluationContext {
            scope: FunctionScope::Node,
            position: [0.5; 2],
            size: [256.0; 2],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &Default::default(),
        };
        assert!(lower(&compile(&graph, 0).unwrap(), &frame).is_some());
        let fractional = EvaluationContext { size: [f32::from_bits(1); 2], ..frame };
        assert!(lower(&compile(&graph, 0).unwrap(), &fractional).is_none());
        graph.nodes.iter_mut().find(|node| node.id == cell).unwrap().op = "ceil".into();
        assert!(lower(&compile(&graph, 0).unwrap(), &frame).is_none());
    }
}
