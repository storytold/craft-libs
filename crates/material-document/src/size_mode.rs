use serde::{Deserialize, Serialize};

/// How a node's output size follows its surroundings ("Output size" base parameter)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SizeMode {
    /// The size of the main (first connected) input; the graph size when none is connected
    #[default]
    RelativeToInput,
    /// The graph ("parent") size
    RelativeToParent,
    /// `offset` is the absolute log2 size (e.g. 10 = 1024 px)
    Absolute,
}

/// The authored base for a relative graph output size and its signed offsets in octaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GraphSizeOffset {
    Input([i32; 2]),
    Parent([i32; 2]),
}

/// Apply per-axis log2 offsets and carry requested exponents below a single texel to descendants.
pub fn offset_dimensions(parent: [u32; 2], underflow: [i32; 2], offset: [i32; 2]) -> ([u32; 2], [i32; 2]) {
    let (size, underflow, _) = offset_dimensions_with_clipping(parent, underflow, offset);
    (size, underflow)
}

/// Resolve relative dimensions and report which axes requested more than the largest texture.
pub fn offset_dimensions_with_clipping(parent: [u32; 2], underflow: [i32; 2], offset: [i32; 2]) -> ([u32; 2], [i32; 2], [bool; 2]) {
    let maximum = f64::from(1u32 << crate::MAX_SIZE_LOG2);
    let shift: [i32; 2] = std::array::from_fn(|axis| underflow[axis].saturating_add(clamp_offset(offset[axis])));
    let requested: [f64; 2] = std::array::from_fn(|axis| (f64::from(parent[axis]) * 2f64.powi(shift[axis])).round());

    // Internal images may be one texel; the editor minimum would break size functions
    let size = requested.map(|side| side.clamp(1.0, maximum) as u32);
    let size_underflow =
        std::array::from_fn(|axis| if parent[axis].is_power_of_two() { shift[axis].saturating_add(parent[axis].ilog2() as i32).min(0) } else { 0 });

    (size, size_underflow, requested.map(|side| side > maximum))
}

pub(crate) fn clamp_offset(offset: i32) -> i32 {
    // Authored relative changes range from twelve octaves down to the largest texture exponent
    const MIN_RELATIVE_OFFSET: i32 = -12;
    offset.clamp(MIN_RELATIVE_OFFSET, crate::MAX_SIZE_LOG2 as i32)
}
