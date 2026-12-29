//! Operand lists for acyclic property programs with branches. The GPU evaluates
//! registers on first use, so shared random draws and assignments occur once.
use super::{ProgramCode, pattern_bindings};
use craft_material_document::ValueType;
use std::{collections::BTreeMap, fmt::Write};

pub(super) struct PatternSchedule {
    instructions: Vec<[u32; 4]>,
    operations: BTreeMap<String, u32>,
}

impl PatternSchedule {
    pub fn new(count: usize) -> Self {
        Self { instructions: vec![[0; 4]; count], operations: BTreeMap::new() }
    }

    // The first four registers fit one load. Longer calls keep their remaining operands in the body
    pub fn operand(kind: ValueType, slot: usize) -> Option<String> {
        (slot < 4).then(|| pattern_bindings::unpack(kind, &format!("values[args[{slot}]]")))
    }

    pub fn fits_call_base(inputs: &[usize]) -> bool {
        (1..4).contains(&inputs.len())
    }

    pub fn operation(
        &mut self,
        constants: &mut Vec<[u32; 4]>,
        index: usize,
        inputs: &[usize],
        literal: Option<u32>,
        call_base: Option<u32>,
        body: String,
    ) -> Option<()> {
        // Share code only when the entire typed operation, including its side effects, matches
        let next = u32::try_from(self.operations.len()).ok()?;
        let opcode = *self.operations.entry(body).or_insert(next);
        let offset = match literal {
            Some(row) if inputs.is_empty() => row,
            Some(_) => return None,
            None => store_operands(constants, inputs)?,
        };

        if let Some(base) = call_base {
            if !Self::fits_call_base(inputs) {
                return None;
            }

            constants.get_mut(offset as usize)?[3] = base;
        }

        *self.instructions.get_mut(index)? = [opcode, offset, u32::try_from(inputs.len()).ok()?, 0];
        Some(())
    }

    pub fn branch(&mut self, constants: &mut Vec<[u32; 4]>, program: &ProgramCode, index: usize, pending: &mut Vec<usize>) -> Option<()> {
        let &[condition, yes, no] = program.instructions.get(index)?.inputs.as_slice() else { return None };
        let branches = program.pattern_branches.get(&index);
        let start = pending.len();

        // The skipped arm can still consume random draws. Preserve their order around the selected value
        pending.extend([condition, yes]);
        pending.extend_from_slice(branches.map_or(&[], |branch| branch.skipped(true)));
        let middle = pending.len();
        pending.extend_from_slice(branches.map_or(&[], |branch| branch.skipped(false)));
        pending.push(no);

        let offset = store_operands(constants, &pending[start..])?;
        let positive = u32::try_from(middle - start - 1).ok()?;
        let negative = u32::try_from(pending.len() - middle).ok()?;
        *self.instructions.get_mut(index)? = [0, offset, positive, negative];
        Some(())
    }

    pub fn emit(self, constants: &mut Vec<[u32; 4]>, program: &ProgramCode, output: &mut String, offset: &str) -> Option<()> {
        let mut cases = String::new();
        for (body, opcode) in self.operations {
            writeln!(cases, "case {opcode}u: {{\n{body} }}").ok()?;
        }

        let root = program.output;
        let result = pattern_bindings::unpack(ValueType::from_code(program.output_type())?, &format!("values[{root}]"));
        let count = self.instructions.len();
        constants.extend(self.instructions);
        writeln!(output, include_str!("pattern_schedule.wgsl"), count = count, root = root, offset = offset, cases = cases, result = result).ok()
    }
}

fn store_operands(constants: &mut Vec<[u32; 4]>, inputs: &[usize]) -> Option<u32> {
    // Slot zero contains the seed and is always safe to load for a nullary operation
    if inputs.is_empty() {
        return Some(0);
    }

    let offset = u32::try_from(constants.len()).ok()?;
    for chunk in inputs.chunks(4) {
        let mut row = [0; 4];
        for (word, &register) in row.iter_mut().zip(chunk) {
            *word = u32::try_from(register).ok()?;
        }
        constants.push(row);
    }
    Some(offset)
}
