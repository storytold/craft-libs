//! Straight-line GPU functions have no writes. Reuse a register only for the
//! same typed expression over the same operands, including its rounding rules.
use craft_material_document::ValueType;
use std::{collections::BTreeMap, fmt::Write};

#[derive(Default)]
pub(super) struct GpuRegisters {
    expressions: BTreeMap<(u32, String), usize>,
    pub body: String,
}

impl GpuRegisters {
    pub fn emit(&mut self, kind: ValueType, expression: String) -> Option<usize> {
        use std::collections::btree_map::Entry;

        let index = self.expressions.len();
        match self.expressions.entry((kind as u32, expression)) {
            Entry::Occupied(existing) => Some(*existing.get()),
            Entry::Vacant(slot) => {
                writeln!(self.body, "    let r{index} = {};", slot.key().1).ok()?;
                slot.insert(index);
                Some(index)
            }
        }
    }
}
