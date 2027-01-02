use super::{FunctionScope, ProgramCode, arithmetic, instruction::Instruction, value_type};
use craft_material_document::Value;

// Fold only stored operands because literal getters can be rebound between cooks
// Shaders, diagnostics and type queries still use the original instructions
pub(super) fn fold(program: &mut ProgramCode) {
    if program.instructions.iter().any(|op| {
        op.call.is_some()
            || op.pixel_product_sum.is_some()
            || op.reciprocal_factor.is_some()
            || op.pixel_interval.is_some()
            || matches!(op.definition.id, "while" | "sequence" | "set" | "ifelse")
    }) {
        return;
    }

    let mut arguments = Vec::new();
    'instruction: for i in 0..program.instructions.len() {
        let (inputs, next) = program.instructions.split_at_mut(i);
        let Some(op) = next.first_mut() else { break };
        if !op.literal
            || !matches!(
                op.definition.id,
                "add" | "sub" | "mul" | "mulscalar" | "div" | "mod" | "min" | "max" | "abs" | "neg" | "floor" | "ceil" | "sqrt"
            )
        {
            continue;
        }

        arguments.clear();
        for &input in &op.inputs {
            let Some(value) = inputs.get(input).and_then(constant) else { continue 'instruction };
            arguments.push(value);
        }
        if let Ok(value) = arithmetic::evaluate(op, &arguments, &mut Default::default(), FunctionScope::Node)
            && value_type::type_code(&value) == op.type_code
            && value.as_vec4().is_some_and(|v| v.into_iter().all(f32::is_finite))
        {
            op.folded = Some(Box::new(value));
        }
    }
}

fn constant(op: &Instruction) -> Option<Value> {
    if op.definition.id.starts_with("const_") {
        let value = op.value.as_ref()?;
        if value_type::type_code(value) == op.type_code {
            return value_type::canonical(value.clone()).ok();
        }
    }
    op.folded.as_deref().cloned()
}
