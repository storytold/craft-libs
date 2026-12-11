//! Voxel value types a grid can hold, and IEEE 754 half-precision conversion.

use std::fmt::Debug;

mod sealed {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for [f32; 3] {}
}

/// A voxel value this crate reads and writes: `f32` (scalar grids such as density or
/// temperature) or `[f32; 3]` (vector grids such as velocity). Sealed: the file layout of each
/// type is fixed by the format.
pub trait Value: Copy + PartialEq + Debug + Send + Sync + 'static + sealed::Sealed {
    /// Number of `f32` components in one value.
    const COMPONENTS: usize;
    /// The tree type name the format uses for this value type with the standard 5-4-3 layout.
    const TREE_TYPE: &'static str;

    /// The zero value (written in internal-node slots that hold a child).
    fn zero() -> Self;
    /// The value with every component negated (the format's "minus background").
    #[must_use]
    fn negated(self) -> Self;
    /// Builds a value from exactly [`Value::COMPONENTS`] components; `None` for another count.
    fn from_components(components: &[f32]) -> Option<Self>;
    /// Appends the components to `out`.
    fn push_components(self, out: &mut Vec<f32>);
    /// Bitwise equality (`-0.0` differs from `0.0`, a NaN equals the same NaN), so that the
    /// writer's choice of inactive-value encoding never changes a stored bit.
    fn same_bits(self, other: Self) -> bool;
}

impl Value for f32 {
    const COMPONENTS: usize = 1;
    const TREE_TYPE: &'static str = "Tree_float_5_4_3";

    fn zero() -> Self {
        0.0
    }
    fn negated(self) -> Self {
        -self
    }
    fn from_components(components: &[f32]) -> Option<Self> {
        match components {
            [v] => Some(*v),
            _ => None,
        }
    }
    fn push_components(self, out: &mut Vec<f32>) {
        out.push(self);
    }
    fn same_bits(self, other: Self) -> bool {
        self.to_bits() == other.to_bits()
    }
}

impl Value for [f32; 3] {
    const COMPONENTS: usize = 3;
    const TREE_TYPE: &'static str = "Tree_vec3s_5_4_3";

    fn zero() -> Self {
        [0.0; 3]
    }
    fn negated(self) -> Self {
        [-self[0], -self[1], -self[2]]
    }
    fn from_components(components: &[f32]) -> Option<Self> {
        match components {
            [x, y, z] => Some([*x, *y, *z]),
            _ => None,
        }
    }
    fn push_components(self, out: &mut Vec<f32>) {
        out.extend_from_slice(&self);
    }
    fn same_bits(self, other: Self) -> bool {
        self.iter().zip(other.iter()).all(|(a, b)| a.to_bits() == b.to_bits())
    }
}

/// Converts an IEEE 754 binary16 value to `f32` (exact: every half is representable).
#[must_use]
pub fn f16_to_f32(h: u16) -> f32 {
    let negative = h & 0x8000 != 0;
    let exponent = u32::from((h >> 10) & 0x1f);
    let mantissa = u32::from(h & 0x03ff);
    let sign = if negative { 0x8000_0000_u32 } else { 0 };
    match exponent {
        0 => {
            // Zero or subnormal: mantissa * 2^-24, exact in f32.
            let magnitude = mantissa as f32 * (1.0 / 16_777_216.0);
            if negative { -magnitude } else { magnitude }
        }
        0x1f => f32::from_bits(sign | 0x7f80_0000 | (mantissa << 13)),
        _ => f32::from_bits(sign | ((exponent + 112) << 23) | (mantissa << 13)),
    }
}

/// Converts `f32` to IEEE 754 binary16, rounding to nearest with ties to even. Values beyond
/// the half range become infinity; NaN stays NaN.
#[must_use]
pub fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exponent = (bits >> 23) & 0xff;
    let mantissa = bits & 0x007f_ffff;
    if exponent == 0xff {
        if mantissa == 0 {
            return sign | 0x7c00;
        }
        // Keep the top payload bits and force a quiet NaN.
        return sign | 0x7e00 | ((mantissa >> 13) as u16 & 0x03ff);
    }
    // Rebias: half exponent = float exponent - 127 + 15.
    let half_exponent = i64::from(exponent) - 112;
    if half_exponent >= 0x1f {
        return sign | 0x7c00;
    }
    if half_exponent <= 0 {
        if half_exponent < -10 {
            return sign;
        }
        let full = mantissa | 0x0080_0000;
        let shift = u32::try_from(14 - half_exponent).unwrap_or(31);
        let q = round_shift(full, shift);
        return sign | (q as u16);
    }
    let q = round_shift(mantissa, 13);
    // A carry out of the mantissa rounds up into the exponent, reaching infinity at the top.
    let combined = (u32::try_from(half_exponent).unwrap_or(0) << 10) + q;
    sign | (combined.min(0x7c00) as u16)
}

/// `value >> shift`, rounded to nearest with ties to even. `shift` is in `1..=31`.
fn round_shift(value: u32, shift: u32) -> u32 {
    let shift = shift.clamp(1, 31);
    let q = value >> shift;
    let rem = value & ((1u32 << shift) - 1);
    let half = 1u32 << (shift - 1);
    if rem > half || (rem == half && q & 1 == 1) { q + 1 } else { q }
}

/// Rounds a value to the nearest half-precision value, as stored in a half-float grid.
#[must_use]
pub fn round_to_half<T: Value>(value: T) -> T {
    let mut components = Vec::with_capacity(T::COMPONENTS);
    value.push_components(&mut components);
    for c in &mut components {
        *c = f16_to_f32(f32_to_f16(*c));
    }
    T::from_components(&components).unwrap_or(value)
}
