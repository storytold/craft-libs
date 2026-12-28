use crate::atomic::MaterialInput;
use craft_material_document::OutputFormat;
use craft_texture::Kind;

/// The side of an image tile of [`GpuRaster::tiles`], in pixels.
pub const TILE_SIDE: u32 = 8;

/// Procedural and image stamps and the ordered stamp indices for each tile.
pub struct GpuRaster<'a> {
    pub size: [u32; 2],
    pub kind: Kind,
    pub background: [f32; 4],
    pub source: Option<MaterialInput<'a>>,
    pub images: Vec<Option<MaterialInput<'a>>>,
    pub input_formats: Vec<OutputFormat>,
    pub resize_format: OutputFormat,
    pub tiling: [bool; 2],
    pub stamps: Vec<[u32; 64]>,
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
