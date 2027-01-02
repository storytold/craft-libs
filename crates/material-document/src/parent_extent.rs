/// A relative output's octave offset from the document parent and the ceiling imposed by its ancestors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ParentExtent {
    offset: [i32; 2],
    ceiling: [i32; 2],
}

impl Default for ParentExtent {
    fn default() -> Self {
        Self { offset: [0; 2], ceiling: [crate::MAX_SIZE_LOG2 as i32; 2] }
    }
}

impl ParentExtent {
    /// Compose a node or graph offset, applying its own upper texture limit after inheritance.
    pub fn shifted(self, shift: [i32; 2]) -> Self {
        let shift = shift.map(crate::size_mode::clamp_offset);
        Self {
            offset: std::array::from_fn(|i| self.offset[i].saturating_add(shift[i])),
            ceiling: std::array::from_fn(|i| self.ceiling[i].saturating_add(shift[i]).min(crate::MAX_SIZE_LOG2 as i32)),
        }
    }

    /// Apply the same relative offsets and intermediate texture limits at a new document Parent Size.
    pub fn at(self, parent: [u32; 2]) -> [u32; 2] {
        std::array::from_fn(|i| 1 << (parent[i].max(1).ilog2() as i32).saturating_add(self.offset[i]).min(self.ceiling[i]).max(0))
    }
}
