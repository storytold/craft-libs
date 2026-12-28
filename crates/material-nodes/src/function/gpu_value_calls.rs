//! Lower linked value functions before computing the shader cache key. A changed
//! body changes the instruction stream even when the caller's ports stay fixed.
use crate::function::{Program, ProgramCode, SystemVariable, instruction::Instruction};
use craft_material_document::Value;
use std::{collections::BTreeMap, sync::Arc};

pub(super) fn expand(program: &Program) -> Option<Program> {
    // Keep the same expansion budget as the linked node property shader
    const MAX_OPS: usize = 256;
    let mut instructions = Vec::new();
    let mut remaining = MAX_OPS;
    let output = append(program, &BTreeMap::new(), &mut instructions, &mut remaining, 0)?;
    let code = ProgramCode {
        instructions,
        output,
        straight_line_steps: program.straight_line_steps,
        processor_branches: BTreeMap::new(),
        pattern_branches: BTreeMap::new(),
        pattern_components: BTreeMap::new(),
        sequence_prefixes: Vec::new(),
        loop_sums: BTreeMap::new(),
    };
    Some(Program { code: Arc::new(code), seed: program.seed, source_ids: None })
}

fn append(
    code: &ProgramCode,
    arguments: &BTreeMap<&str, usize>,
    output: &mut Vec<Instruction>,
    remaining: &mut usize,
    depth: usize,
) -> Option<usize> {
    const MAX_DEPTH: usize = 8;
    if depth > MAX_DEPTH {
        return None;
    }

    // Pattern planning may append channel projections beyond the value output
    let body = code.instructions.get(..=code.output)?;
    *remaining = remaining.checked_sub(body.len())?;
    let mut registers = Vec::with_capacity(body.len());
    for op in body {
        let id = op.definition.id;
        if !op.control_registers.is_empty()
            || matches!(id, "set" | "rand" | "while" | "sequence" | "isdefined")
            || matches!(op.value, Some(Value::Function(_) | Value::PatternGraph(_) | Value::Gradient(_) | Value::Curve(_)))
        {
            return None;
        }

        let inputs = op.inputs.iter().map(|&i| registers.get(i).copied()).collect::<Option<Vec<usize>>>()?;
        let register = if let Some(call) = &op.call {
            if call.exports || call.inputs.len() != inputs.len() {
                return None;
            }

            let locals = call.inputs.iter().map(String::as_str).zip(inputs).collect();
            append(&call.program, &locals, output, remaining, depth + 1)?
        } else if depth > 0 && id.starts_with("get_") {
            // A free name or an unwired default needs the evaluator's call frame
            let Some(Value::Text(name)) = &op.value else { return None };
            if SystemVariable::named(name).is_some() {
                return None;
            }
            *arguments.get(name.as_str())?
        } else {
            let mut instruction = Instruction::new(op.id, op.definition, inputs, op.value.clone(), op.type_code);
            instruction.literal = op.literal;
            instruction.literal_divisor = op.literal_divisor;
            output.push(instruction);
            output.len() - 1
        };
        if output.get(register)?.type_code != op.type_code {
            return None;
        }
        registers.push(register);
    }
    registers.get(code.output).copied()
}

#[cfg(test)]
#[path = "gpu_value_calls.test.rs"]
mod tests;
