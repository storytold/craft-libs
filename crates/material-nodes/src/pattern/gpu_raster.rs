use crate::atomic::MaterialInput;
use craft_material_document::OutputFormat;
use craft_texture::Kind;

/// The side of an image tile of [`GpuRaster::tiles`], in pixels.
pub const TILE_SIDE: u32 = 8;

/// Procedural and image stamps and the ordered stamp indices for each tile.
pub struct GpuRaster<'a> {
    /// Width and height of the output in pixels.
    pub size: [u32; 2],
    /// The channels of the output.
    pub kind: Kind,
    /// The color under the stamps when there is no `source`.
    pub background: [f32; 4],
    /// The image under the stamps, resized to `size`.
    pub source: Option<MaterialInput<'a>>,
    /// The images that stamps can draw.
    pub images: Vec<Option<MaterialInput<'a>>>,
    /// The storage format of `source`, followed by those of `images`.
    pub input_formats: Vec<OutputFormat>,
    /// The storage format of each level while an input is resized.
    pub resize_format: OutputFormat,
    /// Whether the output repeats along x and along y.
    pub tiling: [bool; 2],
    /// The packed words of each stamp, in the layout of the device's stamp shader.
    pub stamps: Vec<[u32; 64]>,
    /// For each tile in row order the index in this list of its first stamp number, one more index for the end, and
    /// then the stamp numbers. Tables that stamps refer to can follow.
    pub tiles: Vec<u32>,
}

impl<'a> GpuRaster<'a> {
    /// Use the same stored resize levels as a pattern background without drawing any stamps.
    pub(crate) fn background_only(
        input: MaterialInput<'a>,
        source_format: OutputFormat,
        size: [u32; 2],
        resize_format: OutputFormat,
        tiling: [bool; 2],
    ) -> Self {
        let [w, h] = size.map(|n| n.div_ceil(TILE_SIDE));
        let offset = w * h + 1;
        Self {
            size,
            kind: input.kind(),
            background: [0.0; 4],
            source: Some(input),
            images: Vec::new(),
            input_formats: vec![source_format],
            resize_format,
            tiling,
            stamps: Vec::new(),
            tiles: vec![offset; offset as usize],
        }
    }
}
