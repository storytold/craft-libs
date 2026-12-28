use craft_material_document::OutputFormat;
use craft_texture::Kind;

/// What a caller stores after running a [`GpuFunction`](super::GpuFunction).
#[derive(Clone, Copy)]
pub enum GpuFunctionOutput {
    /// One value, returned by a single call of the shader function
    Value,
    /// An image with one call for each pixel
    Image {
        /// The width and height of the output in pixels
        size: [u32; 2],
        /// Whether the image has one gray channel or four color channels
        kind: Kind,
        /// The format the caller uses to store the result
        format: OutputFormat,
    },
}
