//! Adapt the pixel compiler of `craft-material-graph` to the verified subset of this crate's programs.

use super::{EvaluationContext, FunctionScope, Program, ProgramCache, ProgramKey, instruction::Instruction, operation, value_type};
use craft_material_document::{Value, ValueType};
use craft_material_graph::{
    func::{FnEnv, Prog, Value as ShaderValue},
    graph::{Graph, Node},
};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, RwLock},
};

#[path = "pixel_program.rs"]
mod pixel_program;
mod register;
mod source;
use pixel_program::PixelProgram;
use register::Register;
use source::Source;

/// The shader returned by [`compile_pixel_shader`]. Its `source` declares `fn evaluate_pixel(pos: vec2f) -> f32`.
/// Its `uniforms` are the rows of `parameters` starting at row 1. [`compile_pixel_shader`] always returns
/// `grey` as true and an empty list of images.
pub use craft_material_graph::func::PixelShader;

/// Lower pure position-dependent grayscale programs to the shared WGSL compiler.
/// Compute position-independent expressions with this crate's arithmetic before binding uniforms.
///
/// The source declares `fn evaluate_pixel(pos: vec2f) -> f32` and reads its uniforms from `parameters[1]` on.
/// Returns `None` unless the scope is `FunctionScope::PixelProcessor` and every operation that depends on the
/// position is a swizzle, a comparison, a Boolean operation or a choice. Also returns `None` for a
/// position-independent operation that this function cannot evaluate, such as `floor`.
pub fn compile_pixel_shader(program: &Program, frame: &EvaluationContext<'_>) -> Option<PixelShader> {
    if frame.scope != FunctionScope::PixelProcessor || program.output_type() != ValueType::Float as u32 {
        return None;
    }

    const PIXEL_PROGRAM_BYTES: usize = 2 * 1024 * 1024;
    static CACHE: LazyLock<RwLock<ProgramCache<PixelProgram>>> = LazyLock::new(|| RwLock::new(ProgramCache::new(PIXEL_PROGRAM_BYTES)));
    let key = ProgramKey::shader(program, true, &BTreeMap::new());
    let cached = key.as_ref().and_then(|key| CACHE.read().ok()?.get(key));
    if let Some(compiled) = cached {
        return compiled.bind(program, frame);
    }

    let (shader, compiled) = build(program, frame)?;
    if let Some(key) = key
        && let Some(compiled) = compiled
        && let Ok(mut cache) = CACHE.write()
    {
        let bytes = compiled.cache_bytes();
        cache.insert(key, Arc::new(compiled), bytes);
    }
    Some(shader)
}

fn build(program: &Program, frame: &EvaluationContext<'_>) -> Option<(PixelShader, Option<PixelProgram>)> {
    #[cfg(test)]
    COMPILES.with(|count| count.set(count.get() + 1));

    let mut registers = Vec::with_capacity(program.instructions.len());
    for instruction in &program.instructions {
        registers.push(lower(instruction, &registers, frame)?);
    }
    if matches!(&registers.get(program.output)?.source, Source::Constant(_)) {
        return None;
    }

    let mut graph = Graph::default();
    graph.meta.insert("float32".into(), "1".into());
    let mut environment = FnEnv::new(frame.size.map(f64::from));
    let result = u32::try_from(program.output).ok()?;
    let mut pending = vec![result];
    let mut uniforms = Vec::new();
    while let Some(index) = pending.pop() {
        if graph.nodes.contains_key(&index) {
            continue;
        }

        let node = match &registers.get(index as usize)?.source {
            Source::Constant(value) => {
                uniforms.push(index as usize);
                uniform(index, value, &mut environment)?
            }
            Source::Pixel(node) => {
                // The portable compiler visits inputs depth-first in slot order
                for &input in program.instructions.get(index as usize)?.inputs.iter().rev() {
                    pending.push(u32::try_from(input).ok()?);
                }
                node.clone()
            }
        };
        graph.nodes.insert(index, node);
    }
    graph.nodes.insert(u32::try_from(registers.len()).ok()?, linked("f_out", &["in"], &[program.output])?);
    let shader = Prog::compile(&graph, &BTreeMap::new()).ok()?.pixel_shader(&environment).filter(|shader| shader.grey && shader.images.is_empty())?;
    let compiled = PixelProgram::new(&shader, &registers, uniforms);
    Some((shader, compiled))
}

#[cfg(test)]
thread_local! {
    static COMPILES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn lower(instruction: &Instruction, prior: &[Register], frame: &EvaluationContext<'_>) -> Option<Register> {
    if instruction.call.is_some()
        || instruction.reciprocal_factor.is_some()
        || instruction.pixel_product_sum.is_some()
        || instruction.pixel_interval.is_some()
        || !instruction.control_registers.is_empty()
    {
        return None;
    }

    let op = instruction.definition.id;
    let kind = ValueType::from_code(instruction.type_code)?;
    let source = if op == "get_float2" && matches!(&instruction.value, Some(Value::Text(name)) if name == "$pos") && kind == ValueType::Float2 {
        Source::Pixel(Node { kind: "f_pos".into(), ..Node::default() })
    } else {
        let inputs = instruction.inputs.iter().map(|&index| prior.get(index)).collect::<Option<Vec<_>>>()?;
        let known = inputs
            .iter()
            .map(|input| match &input.source {
                Source::Constant(value) => Some(value.clone()),
                Source::Pixel(_) => None,
            })
            .collect::<Option<Vec<_>>>();
        if let Some(values) = known {
            Source::Constant(fold(instruction, &values, frame)?)
        } else {
            Source::Pixel(varying(instruction, kind, &inputs)?)
        }
    };
    if matches!(&source, Source::Constant(value) if ValueType::of(value) != Some(kind)) {
        return None;
    }

    Some(Register { kind, source })
}

fn fold(instruction: &Instruction, inputs: &[Value], frame: &EvaluationContext<'_>) -> Option<Value> {
    let op = instruction.definition.id;
    if op == "ifelse" {
        let [Value::Bool(condition), when_true, when_false] = inputs else { return None };
        return Some(if *condition { when_true.clone() } else { when_false.clone() });
    }

    if op.starts_with("const_")
        || op.starts_with("get_")
        || matches!(
            op,
            "swizzle1"
                | "swizzle2"
                | "swizzle3"
                | "swizzle4"
                | "add"
                | "sub"
                | "mul"
                | "mulscalar"
                | "gt"
                | "gteq"
                | "lr"
                | "lreq"
                | "eq"
                | "noteq"
                | "and"
                | "or"
                | "not"
        )
    {
        return operation::evaluate(instruction, inputs, &mut BTreeMap::new(), &mut crate::random::FunctionRandom::default(), frame, None, None).ok();
    }

    None
}

fn varying(instruction: &Instruction, kind: ValueType, inputs: &[&Register]) -> Option<Node> {
    use ValueType::{Boolean, Float};
    let op = instruction.definition.id;
    let a = inputs.first()?.kind;
    let b = inputs.get(1).map(|input| input.kind);
    let (operation, slots): (_, &[_]) = match op {
        "swizzle1" | "swizzle2" | "swizzle3" | "swizzle4" => return swizzle(instruction, a, kind),
        "ifelse" if a == Boolean && b == Some(kind) && inputs.get(2)?.kind == kind && matches!(kind, Boolean | Float) => {
            ("f_if", &["cond", "a", "b"])
        }
        "not" if kind == Boolean && a == Boolean => ("f_not", &["a"]),
        "and" | "or" if kind == Boolean && a == Boolean && b == Some(Boolean) => (if op == "and" { "f_and" } else { "f_or" }, &["a", "b"]),
        _ if kind == Boolean && a == Float && b == Some(Float) => {
            let comparison = match op {
                "lr" => "f_lt",
                "lreq" => "f_le",
                "gt" => "f_gt",
                "gteq" => "f_ge",
                "eq" => "f_eq",
                "noteq" => "f_ne",
                _ => return None,
            };
            (comparison, &["a", "b"])
        }
        _ => return None,
    };
    linked(operation, slots, &instruction.inputs)
}

fn swizzle(instruction: &Instruction, input: ValueType, result: ValueType) -> Option<Node> {
    let indices = value_type::integers(instruction.value.as_ref()?).ok()?;
    let index = |lane: i32| "xyzw".chars().take(float_lanes(input)?).nth(usize::try_from(lane).ok()?);
    let mask: String = indices.into_iter().take(float_lanes(result)?).map(index).collect::<Option<_>>()?;
    let mut shader_node = linked("f_swizzle", &["a"], &instruction.inputs)?;
    shader_node.strs.insert("mask".into(), mask);
    Some(shader_node)
}

fn float_lanes(kind: ValueType) -> Option<usize> {
    Some(match kind {
        ValueType::Float => 1,
        ValueType::Float2 => 2,
        ValueType::Float3 => 3,
        ValueType::Float4 => 4,
        _ => return None,
    })
}

fn uniform_words(value: &Value) -> Option<[f32; 4]> {
    if let Value::Bool(value) = value {
        return Some([f32::from(*value), 0.0, 0.0, 0.0]);
    }

    let mut components = value_type::floats(value).ok()?;

    // The portable compiler clears unused lanes when binding an input
    let lanes = float_lanes(ValueType::of(value)?)?;
    components[lanes..].fill(0.0);
    components.iter().all(|value| value.is_finite() && !value.is_subnormal()).then_some(components)
}

fn uniform(index: u32, value: &Value, environment: &mut FnEnv<'_>) -> Option<Node> {
    let (kind, value) = match value {
        Value::Bool(value) => (2.0, ShaderValue::Bool(*value)),
        value => {
            let lanes = float_lanes(ValueType::of(value)?)?;
            (if lanes == 1 { 0.0 } else { (lanes + 1) as f32 }, ShaderValue::vec(lanes as u8, uniform_words(value)?.map(f64::from)))
        }
    };
    let name = format!("uniform_{index}");
    let mut node = Node { kind: "f_input".into(), ..Node::default() };
    node.nums.insert("type".into(), kind);
    node.strs.insert("name".into(), name.clone());
    environment.args.insert(name, value);
    Some(node)
}

fn linked(kind: &str, slots: &[&str], inputs: &[usize]) -> Option<Node> {
    if slots.len() != inputs.len() {
        return None;
    }

    let ins = slots.iter().zip(inputs).map(|(&slot, &index)| Some((slot.to_owned(), u32::try_from(index).ok()?))).collect::<Option<_>>()?;
    Some(Node { kind: kind.into(), ins, ..Node::default() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::function::{EvaluationState, compile};
    use craft_material_document::FunctionGraph;

    #[test]
    fn edge_mask_compiles_with_a_reusable_shader_and_cpu_computed_threshold() {
        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let x = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
        let offset = graph.add("get_float2", &[], Some(Value::Text("edge_cut_offset".into())));
        let offset = graph.add("swizzle1", &[offset], Some(Value::Int(0)));
        let edge = graph.add_constant(Value::Float(0.02));
        let threshold = graph.add("add", &[offset, edge], None);
        let comparison = graph.add("lreq", &[threshold, x], None);
        let dark = graph.add_constant(Value::Float(0.0));
        let bright = graph.add_constant(Value::Float(1.0));
        graph.output = Some(graph.add("ifelse", &[comparison, dark, bright], None));
        let program = compile(&graph, 0).unwrap();
        let first = BTreeMap::from([("edge_cut_offset".into(), Value::Float2([0.25, 0.0]))]);
        let second = BTreeMap::from([("edge_cut_offset".into(), Value::Float2([0.75, 0.0]))]);
        let context = |variables| EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.5; 2],
            size: [64.0, 96.0],
            images: &[],
            image_formats: &[],
            tile: true,
            variables,
        };
        let first = context(&first);
        let second = context(&second);
        let first_shader = compile_pixel_shader(&program, &first).unwrap();
        let mut alternate = graph.clone();
        alternate.nodes.iter_mut().find(|node| node.id == x).unwrap().value = Some(Value::Int(1));
        let other = compile_pixel_shader(&compile(&alternate, 7).unwrap(), &first).unwrap();
        assert_ne!(other.source, first_shader.source);

        let before = COMPILES.with(std::cell::Cell::get);
        let second_shader = compile_pixel_shader(&program, &second).unwrap();
        assert_eq!(COMPILES.with(std::cell::Cell::get), before);
        let fresh = build(&program, &second).unwrap().0;
        assert_eq!(second_shader.uniforms, fresh.uniforms);
        assert_eq!(second_shader.source, fresh.source);
        let mut state = EvaluationState::default();

        assert_eq!(program.evaluate_pixel(&first, &mut state).unwrap(), Value::Float(0.0));
        assert_eq!(program.evaluate_pixel(&second, &mut state).unwrap(), Value::Float(1.0));
        assert!(first_shader.grey && first_shader.images.is_empty());
        assert!(first_shader.source.contains(" <= ") && first_shader.source.contains("select("));
        assert_eq!(first_shader.source, second_shader.source);
        assert!(first_shader.uniforms.iter().any(|value| value[0] == 0.25 + 0.02));
        assert!(second_shader.uniforms.iter().any(|value| value[0] == 0.75 + 0.02));
    }

    #[test]
    fn position_dependent_division_keeps_materialcrafts_cpu_reciprocal() {
        let mut graph = FunctionGraph::input("$pos", ValueType::Float2);
        let x = graph.add("swizzle1", &[graph.output.unwrap()], Some(Value::Int(0)));
        let divisor = graph.add_constant(Value::Float(3.0));
        graph.output = Some(graph.add("div", &[x, divisor], None));
        let program = compile(&graph, 0).unwrap();
        let context = EvaluationContext {
            scope: FunctionScope::PixelProcessor,
            position: [0.5; 2],
            size: [64.0, 96.0],
            images: &[],
            image_formats: &[],
            tile: true,
            variables: &BTreeMap::new(),
        };

        assert!(compile_pixel_shader(&program, &context).is_none());
        assert!(program.evaluate_pixel(&context, &mut EvaluationState::default()).is_ok());
    }
}
