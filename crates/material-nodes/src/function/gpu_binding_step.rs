/// One register's runtime uniform input and magnitude calculation.
#[derive(Clone, Copy)]
pub(super) enum GpuBindingStep {
    Position,
    PixelDivision,
    Normalize,
    Resident(usize),
    Uniform { slot: usize, first: u8, end: u8 },
    ValueDivision,
    SquareRoot,
    Logarithm,
    Dot(usize),
    Interpolation,
    Sample { image: usize, dimensions: bool },
    Forward,
    RoundOutward,
    Maximum(usize, usize),
    Arithmetic { multiply: bool },
    Boolean,
}
