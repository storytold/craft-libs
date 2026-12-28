use craft_material_document::OutputFormat;
use craft_texture::Kind;

/// What a caller stores after running a [`GpuFunction`](super::GpuFunction).
#[derive(Clone, Copy)]
pub enum GpuFunctionOutput {
    /// One value, returned by a single call of the shader function
    Value,
    /// An image with one call for each pixel
    Image { size: [u32; 2], kind: Kind, format: OutputFormat },
}
