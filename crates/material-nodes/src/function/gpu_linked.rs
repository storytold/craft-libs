//! Inline pure, straight-line calls in a node property. Each argument
//! remains a register in the caller's shader. No intermediate value is read back.
use super::{BTreeMap, EvaluationContext, GpuBindingStep, GpuFunction, GpuRegisters, Program, Value, ValueType, Write, expression};
use crate::function::{ProgramCode, SystemVariable, operation};

#[derive(Clone, Copy)]
struct Register {
    index: usize,
    kind: ValueType,
    magnitude: f32,
    // A definite absolute value is required for divisors
    exact: bool,
}

pub(super) fn lower(program: &Program, frame: &EvaluationContext<'_>) -> Option<GpuFunction> {
    let kind = ValueType::from_code(program.output_type())?;
    let width = super::lanes(kind)?;
    if !program.instructions.iter().any(|op| {
        op.call.is_some() || matches!(op.definition.id, "rand" | "div" | "lerp" | "sqrt" | "sin" | "cos" | "atan2" | "floor" | "ceil" | "min" | "max")
    }) {
        return None;
    }

    let mut code = GpuRegisters::default();
    code.body = [include_str!("value_sampler.wgsl"), include_str!("uniform_math.wgsl"), "fn evaluate_function(pos: vec2f) -> vec4f {\n"].concat();
    let mut shader = GpuFunction {
        source: Default::default(),
        uniforms: Vec::new(),
        bindings: Vec::new(),
        kind,
        magnitude: 0.0,
        fixed_uniform_color: false,
        reads_graph_parameter: program.reads_graph_parameter(frame.variables),
    };
    // One draw has no ordering dependency. Multiple draws can be reordered by the evaluator
    let mut draws = program.instructions.iter().filter(|op| op.definition.id == "rand" && op.inputs.len() < 2);
    if draws.next().is_some() {
        if draws.next().is_some() {
            return None;
        }

        let seed = frame.variables.get("$randomseed").and_then(Value::as_i32).map_or(program.seed, |value| value as u32);
        let [multiplier, increment, _] = crate::random::FunctionRandom::uniform(seed).parameters();
        shader.uniforms.push([(seed & 0x00ff_ffff) as f32, multiplier as f32, increment as f32, 0.0]);
        code.body
            .push_str("    let stream = vec3u(parameters[1].xyz);\n    let draw = f32((stream.x * stream.y + stream.z) & 0xffffffu) / 16777216.0;\n");
    }

    let output = emit(program, frame, &BTreeMap::new(), &mut shader, &mut code, &mut 0, 0)?;
    shader.magnitude = output.magnitude;
    let padding = ", 0.0".repeat(4 - width);
    writeln!(code.body, "    return vec4f(r{}{padding});\n}}", output.index).ok()?;
    shader.source = code.body.into();
    Some(shader)
}

fn emit(
    code: &ProgramCode,
    frame: &EvaluationContext<'_>,
    arguments: &BTreeMap<String, Register>,
    shader: &mut GpuFunction,
    output: &mut GpuRegisters,
    count: &mut usize,
    depth: usize,
) -> Option<Register> {
    const MAX_OPS: usize = 256;
    const MAX_DEPTH: usize = 8;
    if depth > MAX_DEPTH || code.instructions.len() > MAX_OPS.checked_sub(*count)? {
        return None;
    }

    let mut registers: Vec<Register> = Vec::with_capacity(code.instructions.len());
    for op in &code.instructions {
        if !op.control_registers.is_empty() || *count >= MAX_OPS {
            return None;
        }

        let kind = ValueType::from_code(op.type_code)?;
        let inputs = op.inputs.iter().map(|&i| registers.get(i).copied()).collect::<Option<Vec<_>>>()?;
        *count += 1;
        if let Some(call) = &op.call {
            if call.exports || call.inputs.len() != inputs.len() {
                return None;
            }

            // Only wired arguments can shadow a getter. Decline unwired defaults
            // and free names, whose values depend on the caller's variable frame
            let locals = call.inputs.iter().cloned().zip(inputs).collect();
            let result = emit(&call.program, frame, &locals, shader, output, count, depth + 1)?;
            if result.kind != kind {
                return None;
            }
            registers.push(result);
            continue;
        }

        let id = op.definition.id;
        let (source, magnitude, exact) = if id == "rand" && depth == 0 && kind == ValueType::Float {
            match inputs.as_slice() {
                [] => ("draw".into(), 1.0, false),
                [range] if range.kind == kind => (format!("draw * r{}", range.index), range.magnitude, false),
                [range, unit] if range.kind == kind && unit.kind == kind => {
                    (format!("r{} * r{}", unit.index, range.index), range.magnitude * unit.magnitude, false)
                }
                _ => return None,
            }
        } else if id.starts_with("get_") && depth > 0 {
            let Some(Value::Text(name)) = &op.value else { return None };
            let argument = *arguments.get(name)?;
            if argument.kind != kind || SystemVariable::named(name).is_some() {
                return None;
            }
            registers.push(argument);
            continue;
        } else if (id.starts_with("get_float") || id.starts_with("const_float"))
            && matches!(kind, ValueType::Float2 | ValueType::Float3 | ValueType::Float4)
        {
            let value = operation::evaluate(op, &[], &mut BTreeMap::new(), &mut Default::default(), frame, None, None).ok()?;
            let components = crate::function::value_type::floats(&value).ok()?;
            if components.iter().any(|value| !value.is_finite() || value.is_subnormal()) {
                return None;
            }

            shader.uniforms.push(components);
            let read = format!("parameters[{}]{}", shader.uniforms.len(), super::suffix(kind)?);
            (read, components.into_iter().map(f32::abs).fold(0.0, f32::max), false)
        } else if matches!(id, "get_float1" | "const_float1" | "get_integer1" | "const_int1") {
            let value = operation::evaluate(op, &[], &mut BTreeMap::new(), &mut Default::default(), frame, None, None).ok()?;
            let component = match value {
                Value::Float(value) if value.is_finite() && !value.is_subnormal() => value,
                Value::Int(value) if (0..=1 << f32::MANTISSA_DIGITS).contains(&value) => value as f32,
                _ => return None,
            };
            shader.uniforms.push([component, 0.0, 0.0, 0.0]);
            let read = format!("parameters[{}].x", shader.uniforms.len());
            (if kind == ValueType::Integer { format!("i32({read})") } else { read }, component.abs(), true)
        } else {
            arithmetic(id, op.value.as_ref(), kind, &inputs, op.literal)?
        };
        if !magnitude.is_finite() || magnitude.is_subnormal() {
            return None;
        }

        let index = output.emit(kind, source)?;
        registers.push(Register { index, kind, magnitude, exact });
    }
    registers.get(code.output).copied()
}

fn arithmetic(id: &str, value: Option<&Value>, kind: ValueType, inputs: &[Register], literal: bool) -> Option<(String, f32, bool)> {
    use ValueType::{Float, Float2};
    let read = |slot: usize| Some(format!("r{}", inputs.get(slot)?.index));
    let types = inputs.iter().map(|r| r.kind).collect::<Vec<_>>();
    let x = read(0)?;
    let a = inputs.first()?.magnitude;
    if kind == Float {
        match (id, types.as_slice()) {
            // Integer uniforms are restricted to nonnegative, exactly representable words
            ("tofloat", [ValueType::Integer]) => return Some((format!("f32({x})"), a, true)),
            ("sin" | "cos", [Float]) if !literal => return Some((format!("pattern_trig({x}, {})", id == "cos"), 1.01, false)),
            ("atan2", [Float2]) if !literal => return Some((format!("pattern_atan2({x})"), 4.0, false)),
            ("sqrt", [Float]) if !literal => return Some((format!("select(0.0, sqrt(max(0.0, {x})), {x} >= 1.17549435e-38)"), a.sqrt(), false)),
            ("lerp", [Float, Float, Float]) => {
                let bound = a + (a + inputs[1].magnitude) * inputs[2].magnitude;
                return Some((format!("{x} + pattern_product({} - {x}, {})", read(1)?, read(2)?), bound, false));
            }
            ("div", [Float, Float]) if inputs[1].exact && inputs[1].magnitude > 0.0 => {
                let bound = a / inputs[1].magnitude;
                if literal && (!inputs[0].exact || !bound.is_normal()) {
                    return None;
                }
                return Some((format!("value_flush1(pattern_divide(value_flush1({x}), {}))", read(1)?), bound, inputs[0].exact));
            }
            _ => {}
        }
    }

    if super::lanes(kind).is_none() || literal && matches!(id, "add" | "sub") {
        return None;
    }

    match (id, types.as_slice()) {
        ("floor" | "ceil", [input]) if *input == kind => return Some((format!("{id}({x})"), a.ceil(), false)),
        ("min" | "max", [left, right]) if *left == kind && *right == kind => {
            return Some((format!("{id}({x}, {})", read(1)?), a.max(inputs[1].magnitude), false));
        }
        _ => {}
    }

    let (source, step) = expression(id, value, kind, &types, read, literal)?;
    let (bound, exact) = match step {
        GpuBindingStep::Forward => (a, inputs[0].exact && !id.starts_with("swizzle")),
        GpuBindingStep::Maximum(0, 1) => (a.max(inputs[1].magnitude), false),
        GpuBindingStep::Arithmetic { multiply: false } => (a + inputs[1].magnitude, false),
        GpuBindingStep::Arithmetic { multiply: true } => {
            let product = a * inputs[1].magnitude;
            let known = inputs[0].exact && inputs[1].exact;
            if literal && (!known || product == 0.0 && a != 0.0 && inputs[1].magnitude != 0.0 || product.is_subnormal()) {
                return None;
            }
            (product, known)
        }
        _ => return None,
    };
    Some((source, bound, exact))
}
