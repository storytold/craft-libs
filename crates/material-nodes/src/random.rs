#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FunctionRandom {
    state: u32,
    multiplier: u32,
    increment: u32,
    uniform: bool,
}

impl FunctionRandom {
    pub(crate) fn uniform(state: u32) -> Self {
        Self { state, multiplier: 16_294_893, increment: 10_493_233, uniform: true }
    }

    pub(crate) fn image(state: u32) -> Self {
        Self { state, multiplier: 3_626_811, increment: 51_137, uniform: false }
    }

    /// Jenkins one-at-a-time mixing over the graph seed and the two normalized F32 coordinate words.
    pub(crate) fn pixel(seed: u32, position: [f32; 2]) -> Self {
        let mut hash = 0_u32;
        for word in [seed, position[0].to_bits(), position[1].to_bits()] {
            let mixed = hash.wrapping_add(word).wrapping_mul(1025);
            hash = mixed ^ (mixed >> 6);
        }
        let mixed = hash.wrapping_mul(9);
        Self::image((mixed ^ (mixed >> 11)).wrapping_mul(32769))
    }

    pub(crate) fn draw(&mut self) -> f32 {
        self.state = self.state.wrapping_mul(self.multiplier).wrapping_add(self.increment) & 0x00ff_ffff;
        if self.uniform { self.state as f32 / 16_777_216.0 } else { (self.state >> 1) as f32 / 8_388_608.0 }
    }

    pub(crate) fn parameters(self) -> [u32; 3] {
        [self.multiplier, self.increment, u32::from(self.uniform)]
    }
}

impl Default for FunctionRandom {
    fn default() -> Self {
        Self::image(0)
    }
}
