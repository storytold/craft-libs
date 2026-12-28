use super::BlurSample;

/// An addressed read from a stored reduction level.
pub struct BlurTap {
    pub level: u32,
    pub sample: BlurSample,
    pub weight: f32,
}
