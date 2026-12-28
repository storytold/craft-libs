use super::{EvaluationContext, FunctionScope, GpuFunctionBinding, Program, ProgramCache, ProgramKey, value_type};
use craft_material_document::{FunctionGraph, OutputFormat, Value, ValueType};
use craft_texture::Kind;
use std::{
    collections::BTreeMap,
    fmt::Write,
    sync::{Arc, LazyLock, RwLock},
};

#[path = "gpu_program.rs"]
mod gpu_program;
use gpu_program::GpuProgram;

#[path = "gpu_binding_step.rs"]
mod gpu_binding_step;
use gpu_binding_step::GpuBindingStep;

#[path = "gpu_registers.rs"]
mod gpu_registers;
use gpu_registers::GpuRegisters;

#[path = "gpu_offset.rs"]
mod gpu_offset;

#[path = "gpu_linked.rs"]
mod gpu_linked;

#[path = "gpu_value_calls.rs"]
mod gpu_value_calls;

#[path = "gpu_value_math.rs"]
mod gpu_value_math;

/// A function as WGSL text with the data it reads. The caller supplies the entry point and the
/// declarations that the crate's README lists.
pub struct GpuFunction {
    /// Declares `fn evaluate_function(pos: vec2f) -> vec4f` and the buffers of `bindings`. `pos` is the pixel
    /// center from 0 to 1; only pixel functions read it. Unused channels of the result are 0, except that a
    /// color pixel has an alpha of 1 when the function returns fewer than four components.
    pub source: Arc<str>,
    /// Rows of `parameters`, starting at `parameters[1]`. The caller owns `parameters[0]`.
    pub uniforms: Vec<[f32; 4]>,
    /// Entry `n` is the storage buffer at `@group(0) @binding(n + 3)`.
    pub bindings: Vec<GpuFunctionBinding>,
    /// The function's own result type, before a pixel is widened or averaged for its image
    pub kind: ValueType,
    /// No component of the result has a larger absolute value. The bound does not cover a division by zero in a
    /// pixel function, which includes a normalized vector whose squared length rounds to 0. The CPU gives an
    /// infinity or NaN there, and WGSL does not define how a shader compares one.
    pub magnitude: f32,
    /// The function reads an entry in [`EvaluationContext::variables`] that is not a literal input.
    /// The read counts even if the value is in `resident` or does not change the result.
    pub reads_graph_parameter: bool,
    /// Fixed colors average their channels before scaling to gray
    pub fixed_uniform_color: bool,
}

fn lanes(kind: ValueType) -> Option<usize> {
    Some(match kind {
        ValueType::Float => 1,
        ValueType::Float2 => 2,
        ValueType::Float3 => 3,
        ValueType::Float4 => 4,
        _ => return None,
    })
}

/// The channels of a `vec4f` that hold a number of this type. A Boolean has none, because no shader writes one.
fn suffix(kind: ValueType) -> Option<&'static str> {
    Some(match kind {
        ValueType::Float => ".x",
        ValueType::Float2 => ".xy",
        ValueType::Float3 => ".xyz",
        ValueType::Float4 => "",
        _ => return None,
    })
}

/// Compile pure functions using the sampling and arithmetic rules of their execution scope.
///
/// - `images` gives the size and kind of the image in each input slot. `frame.image_formats` names their
///   stored formats, which must be integer formats, so the images hold values from 0 to 1. `frame.images` is
///   not read.
/// - `resident` gives the type and the largest absolute value of each variable whose value is already in a
///   device buffer. A Boolean or integer cannot be read that way. A system variable name in `resident`
///   causes compilation to return `None` because the CPU resolves system variables first.
/// - `pixel_color` is whether a pixel function writes a color image, and `None` for the other scopes.
///
/// Returns `None` when the graph does not compile, when an operation, a value or an image format has no
/// matching shader, and for the random seed and pattern scopes. Evaluate the program on the CPU then.
/// In a value processor, a `lerp` or `dot` product below the smallest normal `f32` is 0 in the shader, and
/// [`Program::evaluate`] keeps it.
pub fn compile_gpu_function(
    graph: &FunctionGraph,
    seed: u32,
    literal_inputs: &[String],
    frame: &EvaluationContext<'_>,
    images: &[Option<([u32; 2], Kind)>],
    resident: &BTreeMap<&str, (ValueType, f32)>,
    pixel_color: Option<bool>,
) -> Option<GpuFunction> {
    if !matches!(frame.scope, FunctionScope::Node | FunctionScope::ValueProcessor | FunctionScope::PixelProcessor) {
        return None;
    }
    if pixel_color.is_some() && frame.scope != FunctionScope::PixelProcessor {
        return None;
    }
    if resident.iter().any(|(name, &(_, bound))| bound < 0.0 || bound.is_nan() || super::SystemVariable::named(name).is_some()) {
        return None;
    }

    let value_scope = frame.scope != FunctionScope::PixelProcessor;
    let program: Program = super::compile::compile_program(graph, seed, literal_inputs, (!value_scope).then_some(frame)).ok()?;
    let program = if frame.scope == FunctionScope::ValueProcessor && program.instructions.iter().any(|op| op.call.is_some()) {
        gpu_value_calls::expand(&program)?
    } else {
        program
    };

    // A literal square root keeps a subnormal operand, and the shader reads one from a device buffer as 0
    if literal_inputs.iter().any(|name| resident.contains_key(name.as_str()))
        && program.instructions.iter().any(|op| op.literal && op.definition.id == "sqrt")
    {
        return None;
    }

    let mut shader = bind_program(&program, frame, images, resident, pixel_color, || ProgramKey::function(graph, literal_inputs, Some(frame)))?;
    // A value in a device buffer is not fixed, and the program cannot see that it is there
    shader.fixed_uniform_color = shader.bindings.is_empty() && has_fixed_uniform_color(&program, shader.kind, frame);
    Some(shader)
}

fn has_fixed_uniform_color(program: &Program, kind: ValueType, frame: &EvaluationContext<'_>) -> bool {
    frame.scope == FunctionScope::Node && kind == ValueType::Float4 && program.uses_fixed_uniform_color(frame.variables)
}

/// Lower an already compiled node property without rewalking its graph or looking up the CPU program again.
/// Returns `None` for another scope than `FunctionScope::Node`, for a program that is a single constant or
/// variable, and when an operation or a value has no matching shader. A `lerp` product below the smallest
/// normal `f32` is 0 in the shader, and [`Program::evaluate`] keeps it.
pub fn gpu_parameter(program: &Program, frame: &EvaluationContext<'_>) -> Option<GpuFunction> {
    if frame.scope != FunctionScope::Node {
        return None;
    }

    let mut shader = gpu_offset::lower(program, frame)
        .or_else(|| bind_program(program, frame, &[], &BTreeMap::new(), None, || None))
        .or_else(|| gpu_linked::lower(program, frame))?;
    shader.fixed_uniform_color = has_fixed_uniform_color(program, shader.kind, frame);
    Some(shader)
}

fn bind_program(
    program: &Program,
    frame: &EvaluationContext<'_>,
    images: &[Option<([u32; 2], Kind)>],
    resident: &BTreeMap<&str, (ValueType, f32)>,
    pixel_color: Option<bool>,
    exact_pixel_key: impl FnOnce() -> Option<ProgramKey>,
) -> Option<GpuFunction> {
    let value_scope = frame.scope != FunctionScope::PixelProcessor;

    // A direct link may have a stored fallback
    if frame.scope == FunctionScope::Node && program.instructions.len() <= 1 {
        return None;
    }

    // Some devices flush subnormal products or differences before a comparison, rounding or square root
    // Reject the affected programs before looking up a previously compiled shader
    let value_processor = frame.scope == FunctionScope::ValueProcessor;
    let folded_arithmetic = program.instructions.iter().any(|op| {
        op.literal
            && matches!(op.definition.id, "add" | "sub" | "mul" | "mulscalar")
            && !(value_processor && op.definition.id == "mul" && gpu_value_math::normal_product(program, &op.inputs))
    });
    if folded_arithmetic
        && (frame.scope == FunctionScope::Node
            || program.instructions.iter().any(|op| {
                matches!(op.definition.id, "gt" | "gteq" | "lr" | "lreq" | "eq" | "noteq" | "floor" | "ceil")
                    || op.literal && op.definition.id == "sqrt"
            }))
    {
        return None;
    }

    const GPU_PROGRAM_BYTES: usize = 4 * 1024 * 1024;
    static CACHE: LazyLock<RwLock<ProgramCache<GpuProgram>>> = LazyLock::new(|| RwLock::new(ProgramCache::new(GPU_PROGRAM_BYTES)));

    let key = GpuProgram::key(program, value_scope, images, resident, pixel_color, exact_pixel_key).and_then(|mut key| {
        key.word(u32::from(value_processor))?;
        Some(key)
    });
    let cached = key.as_ref().and_then(|key| CACHE.read().ok()?.get(key));
    if let Some(compiled) = cached {
        return compiled.bind(program, frame, images, resident);
    }

    let compiled = build(program, frame.scope, images, resident, pixel_color)?;
    let shader = compiled.bind(program, frame, images, resident)?;
    if let Some(key) = key
        && let Ok(mut cache) = CACHE.write()
    {
        let bytes = compiled.cache_bytes();
        cache.insert(key, Arc::new(compiled), bytes);
    }
    Some(shader)
}

#[allow(clippy::cognitive_complexity, reason = "one branch for each kind of instruction, moved as is from MaterialCraft")]
fn build(
    program: &Program,
    scope: FunctionScope,
    images: &[Option<([u32; 2], Kind)>],
    resident: &BTreeMap<&str, (ValueType, f32)>,
    pixel_color: Option<bool>,
) -> Option<GpuProgram> {
    #[cfg(test)]
    COMPILES.with(|count| count.set(count.get() + 1));

    let value_scope = scope != FunctionScope::PixelProcessor;
    let mut value_math = false;
    let kind = ValueType::from_code(program.output_type())?;
    lanes(kind)?;
    let mut shader =
        GpuProgram { source: Arc::default(), uniforms: 0, bindings: Vec::new(), kind, steps: Vec::with_capacity(program.instructions.len()) };
    let mut registers = Vec::with_capacity(program.instructions.len());
    let mut names = Vec::with_capacity(program.instructions.len());
    let mut source = String::new();
    let mut code = GpuRegisters::default();
    let mut parameter_row = None;
    for op in &program.instructions {
        if !op.control_registers.is_empty() || !value_scope && (op.pixel_interval.is_some() || op.reciprocal_factor.is_some()) {
            return None;
        }

        let kind = ValueType::from_code(op.type_code)?;
        let name = match &op.value {
            Some(Value::Text(name)) => name.as_str(),
            _ => "",
        };
        let id = op.definition.id;
        let inputs = op.inputs.iter().map(|&i| registers.get(i).copied()).collect::<Option<Vec<_>>>()?;
        let read = |slot: usize| Some(format!("r{}", names.get(*op.inputs.get(slot)?)?));
        let (expression, step) = if let Some(call) = &op.call {
            if value_scope || op.literal || inputs.as_slice() != [kind] || !normalizes_vector(call, kind) {
                return None;
            }

            let width = lanes(kind)?;
            let vector = format!("r{}", code.emit(kind, format!("value_flush{width}({})", read(0)?))?);
            // The CPU's dot product also flushes the first product and every sum
            let mut sum = format!("value_flush1({vector}.y * {vector}.y)");
            for lane in ["x", "z", "w"].iter().take(width - 1) {
                sum = format!("value_flush1(fma({vector}.{lane}, {vector}.{lane}, {sum}))");
            }
            (format!("value_flush{width}({vector} * function_divide(1.0, function_sqrt({sum})))"), GpuBindingStep::Normalize)
        } else if !value_scope && let Some(product) = &op.pixel_product_sum {
            if !matches!(id, "add" | "sub") || inputs.as_slice() != [kind, kind] {
                return None;
            }

            let width = lanes(kind)?;
            let factors = product.shader_factors(id == "sub")?;
            let [Some(a), Some(mut b), Some(c)] = factors.map(|(register, negative)| {
                // A literal expression can leave a subnormal operand, which the CPU flushes before it fuses
                let count = lanes(*registers.get(register)?)?;
                names.get(register).map(|name| format!("value_flush{count}({}r{name})", if negative { "-" } else { "" }))
            }) else {
                return None;
            };
            if width > 1 && registers.get(factors[1].0) == Some(&ValueType::Float) {
                b = format!("vec{width}f({b})");
            }
            (format!("value_flush{width}(fma({a}, {b}, {c}))"), GpuBindingStep::Arithmetic { multiply: false })
        } else if !value_scope && id == "div" && !op.literal_divisor && inputs.as_slice() == [ValueType::Float; 2] && kind == ValueType::Float {
            (format!("function_divide({}, {})", read(0)?, read(1)?), GpuBindingStep::PixelDivision)
        } else if id.starts_with("get_")
            && let Some(&(input_kind, _)) = resident.get(name)
        {
            if kind != input_kind {
                return None;
            }

            let (slot, _) = shader.binding(&mut source, GpuFunctionBinding::Value(name.into()))?;
            (
                format!("bitcast<vec4f>(vec4u(input_{slot}[0], input_{slot}[1], input_{slot}[2], input_{slot}[3])){}", suffix(kind)?),
                GpuBindingStep::Resident(slot),
            )
        } else if id == "get_float2" && name == "$pos" && !value_scope {
            if kind != ValueType::Float2 {
                return None;
            }
            ("pos".into(), GpuBindingStep::Position)
        } else if id.starts_with("const_") || id.starts_with("get_") {
            shader.parameter(kind, &mut parameter_row)?
        } else if matches!(id, "samplelum" | "samplecol") && matches!(inputs.as_slice(), [ValueType::Float2]) {
            if kind != if id == "samplecol" { ValueType::Float4 } else { ValueType::Float } {
                return None;
            }

            let settings = op.value.as_ref().map(value_type::integers).transpose().ok()?.unwrap_or([0; 4]);
            let image = usize::try_from(settings[0]).ok()?;
            let (_, image_kind) = images.get(image).copied().flatten()?;
            let (slot, dimensions) = shader.image(&mut source, image, value_scope)?;
            let step = GpuBindingStep::Sample { image, dimensions };
            let mode = match settings[1] {
                0 => 2,
                2 => 0,
                3 => 1,
                _ => 3,
            };
            let sample = if value_scope {
                let param = shader.uniform();
                format!("sample_{slot}({}, {mode}u, parameters[{param}].xy)", read(0)?)
            } else {
                format!("pixel_sample_{slot}({}, {mode}u)", read(0)?)
            };
            if id == "samplecol" {
                (sample, step)
            } else if image_kind == Kind::Gray {
                (format!("{sample}.x"), step)
            } else {
                (format!("value_gray({sample})"), step)
            }
        } else if scope == FunctionScope::ValueProcessor
            && let Some(lowered) = gpu_value_math::expression(id, kind, &inputs, read, op.literal)
        {
            value_math = true;
            lowered
        } else {
            expression(id, op.value.as_ref(), kind, &inputs, read, op.literal)?
        };
        registers.push(kind);
        shader.steps.push(step);
        // Keep one binding and range check per original instruction even for a shared result
        names.push(code.emit(kind, expression)?);
    }
    let result = format!("r{}", names.get(program.output)?);
    let packed = match (pixel_color, lanes(kind)?) {
        (None, 1) => format!("vec4f({result}, 0.0, 0.0, 0.0)"),
        (None, 2) => format!("vec4f({result}, 0.0, 0.0)"),
        (None, 3) => format!("vec4f({result}, 0.0)"),
        (Some(true), 1) => format!("vec4f(vec3f({result}), 1.0)"),
        (Some(true), 2) => format!("vec4f({result}, 0.0, 1.0)"),
        (Some(true), 3) => format!("vec4f({result}, 1.0)"),
        (Some(false), 1) => format!("vec4f({result}, 0.0, 0.0, 0.0)"),
        (Some(false), 2 | 3) => format!("vec4f({result}.x, 0.0, 0.0, 0.0)"),
        (Some(false), 4) => format!("vec4f(fma({result}.z, 0.33333334, fma({result}.x, 0.33333334, {result}.y * 0.33333334)), 0.0, 0.0, 0.0)"),
        (_, 4) => result,
        _ => return None,
    };
    source.push_str(include_str!("value_sampler.wgsl"));
    if value_math {
        source.push_str(include_str!("uniform_math.wgsl"));
        source.push_str(include_str!("value_math.wgsl"));
    }
    writeln!(source, "fn evaluate_function(pos: vec2f) -> vec4f {{\n{}    return {packed};\n}}", code.body).ok()?;
    shader.source = source.into();
    Some(shader)
}

// Match the resolved vector expression. A linked function can change without changing its name
fn normalizes_vector(call: &super::function_call::FunctionCall, kind: ValueType) -> bool {
    let [argument] = call.inputs.as_slice() else { return false };

    // The evaluator resolves system variables before call arguments with the same name
    if call.exports || super::SystemVariable::named(argument).is_some() || !matches!(kind, ValueType::Float2 | ValueType::Float3 | ValueType::Float4)
    {
        return false;
    }

    let ops = &call.program.instructions;
    let Some(result) = ops.get(call.program.output) else { return false };
    let [vector, inverse] = result.inputs.as_slice() else { return false };
    let (Some(input), Some(div)) = (ops.get(*vector), ops.get(*inverse)) else { return false };
    let [one, length] = div.inputs.as_slice() else { return false };
    let (Some(unit), Some(root)) = (ops.get(*one), ops.get(*length)) else { return false };
    let [square] = root.inputs.as_slice() else { return false };
    let Some(dot) = ops.get(*square) else { return false };
    result.definition.id == "mulscalar"
        && input.definition.id.starts_with("get_float")
        && ValueType::from_code(input.type_code) == Some(kind)
        && matches!(&input.value, Some(Value::Text(name)) if name == argument)
        && div.definition.id == "div"
        && !div.literal_divisor
        && unit.definition.id == "const_float1"
        && unit.value == Some(Value::Float(1.0))
        && root.definition.id == "sqrt"
        && dot.definition.id == "dot"
        && dot.inputs == [*vector; 2]
}

fn expression(
    id: &str,
    setting: Option<&Value>,
    kind: ValueType,
    inputs: &[ValueType],
    read: impl Fn(usize) -> Option<String>,
    literal: bool,
) -> Option<(String, GpuBindingStep)> {
    use ValueType::{Boolean, Float, Integer};
    let [a, rest @ ..] = inputs else { return None };
    let x = read(0)?;
    let result = match (id, rest) {
        ("passthrough", []) if *a == kind => (x, GpuBindingStep::Forward),

        // A folded cast treats negative integers as unsigned words outside the exact float range
        ("tofloat", []) if *a == Integer && kind == Float && !literal => (format!("f32({x})"), GpuBindingStep::Forward),
        ("abs" | "neg", []) if *a == kind && lanes(kind).is_some() => {
            (if id == "abs" { format!("abs({x})") } else { format!("-{x}") }, GpuBindingStep::Forward)
        }
        ("floor" | "ceil", []) if *a == kind && lanes(kind).is_some() => (format!("{id}({x})"), GpuBindingStep::RoundOutward),
        ("add" | "sub" | "mul" | "mulscalar", [b]) if *a == kind && (*b == kind || id == "mulscalar" && *b == Float) => {
            let count = lanes(kind)?;
            let y = read(1)?;
            let operator = match id {
                "add" => "+",
                "sub" => "-",
                _ => "*",
            };
            let convert = |name: &str, count| if literal { name.to_owned() } else { format!("value_flush{count}({name})") };
            let rhs_lanes = lanes(*b)?;
            let arithmetic = format!("{} {operator} {}", convert(&x, count), convert(&y, rhs_lanes));
            (convert(&format!("({arithmetic})"), count), GpuBindingStep::Arithmetic { multiply: operator == "*" })
        }
        ("min" | "max", [b]) if kind == *a && kind == *b && (kind == Integer || lanes(kind).is_some()) => {
            (format!("{id}({x}, {})", read(1)?), GpuBindingStep::Maximum(0, 1))
        }
        ("swizzle1" | "swizzle2" | "swizzle3" | "swizzle4", []) => {
            let setting = setting.map(value_type::integers).transpose().ok()?.unwrap_or([0; 4]);
            let width = lanes(kind)?;
            let source_width = lanes(*a)?;
            let components = setting
                .into_iter()
                .take(width)
                .map(|component| {
                    let component = usize::try_from(component).ok()?;
                    if component >= 4 {
                        return None;
                    }

                    Some(if component >= source_width {
                        "0.0".into()
                    } else if source_width == 1 {
                        x.clone()
                    } else {
                        format!("{x}.{}", "xyzw".chars().nth(component)?)
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            let swizzle = if width == 1 { components.first()?.clone() } else { format!("vec{width}f({})", components.join(", ")) };
            (swizzle, GpuBindingStep::Forward)
        }
        ("vector2" | "vector3" | "vector4", [b]) if lanes(*a)? + lanes(*b)? == lanes(kind)? => {
            (format!("vec{}f({x}, {})", lanes(kind)?, read(1)?), GpuBindingStep::Maximum(0, 1))
        }
        ("ifelse", [b, c]) if *a == Boolean && *b == kind && *c == kind => {
            (format!("select({}, {}, {x})", read(2)?, read(1)?), GpuBindingStep::Maximum(1, 2))
        }
        ("gt" | "gteq" | "lr" | "lreq" | "eq" | "noteq", [b]) if a == b && matches!(a, Float | Integer) && kind == Boolean => {
            let operator = match id {
                "gt" => ">",
                "gteq" => ">=",
                "lr" => "<",
                "lreq" => "<=",
                "eq" => "==",
                _ => "!=",
            };

            // Folded integer comparisons use unsigned words, runtime comparisons use signed values
            let operand = |value| if *a == Integer && literal { format!("bitcast<u32>({value})") } else { value };
            (format!("{} {operator} {}", operand(x), operand(read(1)?)), GpuBindingStep::Boolean)
        }
        ("and" | "or", [b]) if *a == Boolean && *b == Boolean && kind == Boolean => {
            (format!("{x} {} {}", if id == "and" { "&&" } else { "||" }, read(1)?), GpuBindingStep::Boolean)
        }
        ("not", []) if *a == Boolean && kind == Boolean => (format!("!{x}"), GpuBindingStep::Boolean),
        _ => return None,
    };
    Some(result)
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
#[path = "gpu_device.test.rs"]
mod device_tests;

#[cfg(test)]
thread_local! {
    static COMPILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "gpu_function.test.rs"]
mod tests;
