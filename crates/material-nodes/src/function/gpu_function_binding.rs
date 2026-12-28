/// A storage buffer that a [`GpuFunction`](super::GpuFunction) reads.
#[derive(Clone, PartialEq, Eq)]
pub enum GpuFunctionBinding {
    /// The image in this input slot: one `f32` for each gray pixel, or four 16-bit channels in two words for each
    /// color pixel
    Image(usize),
    /// The value of the variable with this name, as the four words of a `vec4f`
    Value(String),
}
