pub enum BlurSample {
    Texel(u32),
    Along { first: u32, second: u32, fraction: u32 },
    Across { index: u32, shift: f32 },
}
