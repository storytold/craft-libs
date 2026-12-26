//! Shared format selection and bounded decoding into neutral vector scenes or raster pixels.
//!
//! Applications own only the mapping from these generic results into their document models and
//! product-specific placement options. Format detection, supported import capabilities, reader
//! selection, unit normalization, and raster codec dispatch live here.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use craft_metafile::{EmfPhysicalSize, Item, Picture, Seg, UnitFacts};
use kurbo::{Affine, BezPath, PathEl, Point};

pub mod write;
pub use craft_file_formats::Format as DetectedFormat;

/// The maximum encoded input accepted by the import facade.
pub const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_SHAPES: usize = 200_000;
const MM_PER_PT: f64 = 25.4 / 72.0;

/// A product-neutral input family supported by this reader registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImportFormat {
    Svg,
    Svgz,
    Dxf,
    Pdf,
    Eps,
    Raster,
    /// Embroidery stitch files (DST, EXP, JEF, PES), read as stitch runs per thread.
    Embroidery,
    /// Windows Metafiles (WMF) and Enhanced Metafiles (EMF, EMF+), read as outlines. Text and
    /// images are left out with a warning.
    Metafile,
}

/// Reader and writer capabilities for one family in the shared registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub format: ImportFormat,
    pub detected_formats: &'static [craft_file_formats::Format],
    pub extensions: &'static [&'static str],
    pub write_extensions: &'static [&'static str],
    pub mime_types: &'static [&'static str],
    pub raster: bool,
    pub vector: bool,
}

/// Format, reader and writer support for callers that build dialogs or query capabilities.
pub const CAPABILITIES: &[Capability] = &[
    Capability {
        format: ImportFormat::Svg,
        detected_formats: &[craft_file_formats::Format::Svg],
        extensions: &["svg"],
        write_extensions: &["svg"],
        mime_types: &["image/svg+xml"],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Svgz,
        detected_formats: &[craft_file_formats::Format::Svgz],
        extensions: &["svgz"],
        write_extensions: &["svgz"],
        mime_types: &["image/svg+xml"],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Dxf,
        detected_formats: &[craft_file_formats::Format::Dxf],
        extensions: &["dxf"],
        write_extensions: &["dxf"],
        mime_types: &["image/vnd.dxf", "application/dxf"],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Pdf,
        detected_formats: &[craft_file_formats::Format::Pdf],
        extensions: &["pdf"],
        write_extensions: &["pdf"],
        mime_types: &["application/pdf"],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Eps,
        detected_formats: &[craft_file_formats::Format::Eps, craft_file_formats::Format::PostScript, craft_file_formats::Format::Illustrator],
        extensions: &["eps", "ps", "ai"],
        write_extensions: &[],
        mime_types: &["application/postscript"],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Raster,
        detected_formats: &[
            craft_file_formats::Format::Png,
            craft_file_formats::Format::Jpeg,
            craft_file_formats::Format::JpegLs,
            craft_file_formats::Format::Bmp,
            craft_file_formats::Format::Gif,
            craft_file_formats::Format::Tiff,
            craft_file_formats::Format::WebP,
            #[cfg(feature = "heif")]
            craft_file_formats::Format::Heif,
        ],
        extensions: &[
            "png",
            "jpg",
            "jpeg",
            "jls",
            "bmp",
            "gif",
            "tif",
            "tiff",
            "webp",
            #[cfg(feature = "heif")]
            "heic",
            #[cfg(feature = "heif")]
            "heif",
            #[cfg(feature = "heif")]
            "hif",
        ],
        write_extensions: &["png", "jpg", "jpeg"],
        mime_types: &[
            "image/png",
            "image/jpeg",
            "image/jls",
            "image/bmp",
            "image/gif",
            "image/tiff",
            "image/webp",
            #[cfg(feature = "heif")]
            "image/heic",
            #[cfg(feature = "heif")]
            "image/heif",
        ],
        raster: true,
        vector: false,
    },
    Capability {
        format: ImportFormat::Embroidery,
        detected_formats: &[],
        extensions: &["dst", "exp", "jef", "pes"],
        write_extensions: &[],
        mime_types: &[],
        raster: false,
        vector: true,
    },
    Capability {
        format: ImportFormat::Metafile,
        detected_formats: &[],
        extensions: &["wmf", "emf"],
        write_extensions: &[],
        mime_types: &["image/wmf", "image/emf"],
        raster: false,
        vector: true,
    },
];

/// A vector path with generic source metadata. `tag` and `layer` are source labels; applications
/// may interpret their own conventions while the geometry and parsing stay shared.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneShape {
    pub path: BezPath,
    pub tag: Option<String>,
    pub class: Option<String>,
    pub stroke: Option<String>,
    /// Parsed RGB stroke color: the source stroke when it is a concrete CSS color, or a color the
    /// importer assigned itself (embroidery threads have no `stroke`).
    pub stroke_rgb: Option<[u8; 3]>,
    pub layer: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VectorScene {
    pub format: ImportFormat,
    pub width_mm: f64,
    pub height_mm: f64,
    pub shapes: Vec<SceneShape>,
    pub warnings: Vec<String>,
    /// Additional warnings omitted by the SVG reader's bounded warning collection.
    pub dropped_warnings: usize,
}

#[derive(Debug, Clone)]
pub struct RasterImage {
    pub format: ImportFormat,
    pub width: u32,
    pub height: u32,
    /// Straight-alpha RGBA pixels, row-major.
    pub rgba: Vec<u8>,
    /// Embedded physical resolution in dots per inch `(x_dpi, y_dpi)`, when present.
    pub dpi: Option<(f32, f32)>,
}

#[derive(Debug, Clone)]
pub enum Imported {
    Vector(VectorScene),
    Raster(RasterImage),
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_input_bytes: usize,
    pub max_shapes: usize,
    pub max_raster_width: u32,
    pub max_raster_height: u32,
    pub max_raster_pixels: u64,
    pub max_raster_alloc_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_shapes: MAX_SHAPES,
            max_raster_width: 10_000,
            max_raster_height: 10_000,
            max_raster_pixels: 16_000_000,
            max_raster_alloc_bytes: 256 * 1024 * 1024,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unrecognized or unsupported import format")]
    Unsupported,
    #[error("input is {size} bytes; limit is {limit}")]
    InputLimit { size: usize, limit: usize },
    #[error("{0}")]
    Decode(String),
    #[error("import produced invalid or non-finite geometry")]
    InvalidGeometry,
    #[error("import exceeds the configured shape limit")]
    ShapeLimit,
    #[error("format writer failed: {0}")]
    Write(String),
}

impl From<craft_pdf::write::WriteError> for Error {
    fn from(error: craft_pdf::write::WriteError) -> Self {
        Self::Write(error.to_string())
    }
}

/// Resolve detected file kinds to this reader registry. Illustrator files with PDF content use
/// the PDF path reader; PostScript-family files use the EPS/PostScript interpreter.
pub fn format_for(name: &str, bytes: &[u8]) -> Option<ImportFormat> {
    use craft_file_formats::Format as F;
    // Stitch files have no entry in the shared detector. PES has a signature; DST, EXP and JEF
    // are named by their extension unless the content has another format's signature. EXP data
    // has no header, so its first stitch can spell a short signature ("BM", "%!", "8BPS", JPEG's
    // `FF D8 FF`, ...): a short signature only counts as another format when more than the
    // signature is there, and a format with nothing more to check yields to the extension.
    let stitch = craft_embroidery::Format::detect(name, bytes);
    if stitch == Some(craft_embroidery::Format::Pes) {
        return Some(ImportFormat::Embroidery);
    }
    let detected = craft_file_formats::detect(name, bytes);
    let bmp_header =
        || matches!(bytes.get(6..10), Some([0, 0, 0, 0])) && matches!(bytes.get(14..18), Some(&[12 | 40 | 52 | 56 | 64 | 108 | 124, 0, 0, 0]));
    let postscript_header = || bytes.starts_with(b"%!PS-Adobe") || bytes.starts_with(b"%PDF-") || bytes.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]);
    let short_signature = |format: F| match format {
        F::Bmp => !bmp_header(),
        F::Eps | F::PostScript | F::Illustrator => !postscript_header(),
        F::Jpeg | F::JpegLs => !jpeg_segments(bytes),
        F::Psd | F::Ase | F::Pdn | F::Tiff | F::OpenExr | F::Affinity => true,
        _ => false,
    };
    // An EMF has a long signature, and so has a placeable WMF when the standard header follows its
    // 22 bytes, so they keep their reader. The placeable key alone or a plain WMF header is short
    // enough to be stitch data.
    let long_metafile_signature = || match craft_metafile::sniff(bytes) {
        Some(craft_metafile::Kind::Emf) => true,
        Some(craft_metafile::Kind::Wmf) => bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A]) && bytes.get(22..).is_some_and(craft_metafile::is_metafile),
        None => false,
    };
    if stitch.is_some() && detected.is_none_or(short_signature) && !long_metafile_signature() {
        return Some(ImportFormat::Embroidery);
    }
    // Metafiles have no entry in the shared detector either; they are known by their headers.
    if craft_metafile::is_metafile(bytes) {
        return Some(ImportFormat::Metafile);
    }
    let detected = detected?;
    route(detected, bytes).or_else(|| match detected {
        // HEIF and AVIF brands are detected even in builds that do not route them. Such a file
        // goes by its name instead; the raster decoder identifies the codec from the bytes.
        F::Heif | F::Avif => route(craft_file_formats::detect(name, &[])?, bytes),
        _ => None,
    })
}

fn route(detected: craft_file_formats::Format, bytes: &[u8]) -> Option<ImportFormat> {
    use craft_file_formats::Format as F;
    match detected {
        F::Svg => Some(ImportFormat::Svg),
        F::Svgz => Some(ImportFormat::Svgz),
        F::Dxf => Some(ImportFormat::Dxf),
        F::Pdf => Some(ImportFormat::Pdf),
        F::Illustrator if bytes.starts_with(b"%PDF-") => Some(ImportFormat::Pdf),
        F::Eps | F::PostScript | F::Illustrator => Some(ImportFormat::Eps),
        F::Png | F::Jpeg | F::JpegLs | F::Bmp | F::Gif | F::Tiff | F::WebP => Some(ImportFormat::Raster),
        #[cfg(feature = "heif")]
        F::Heif => Some(ImportFormat::Raster),
        _ => None,
    }
}

/// Whether the bytes after a JPEG start-of-image marker are marker segments that lead to a frame
/// or scan header (or an SOF55 JPEG-LS header), as a real JPEG's do. Three bytes of stitch data
/// can spell `FF D8 FF`; a chain of segments with valid lengths is not likely to follow.
fn jpeg_segments(bytes: &[u8]) -> bool {
    let mut pos = 2;
    for _ in 0..64 {
        let (Some(&0xFF), Some(&marker)) = (bytes.get(pos), bytes.get(pos + 1)) else {
            return false;
        };
        match marker {
            // A frame header (not DHT, JPG or DAC), a scan header, or an SOF55 JPEG-LS header.
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xDA | 0xF7 => return true,
            // DHT, DQT, DNL, DRI, DHP, EXP, APPn and COM carry a big-endian length.
            0xC4 | 0xDB..=0xDF | 0xE0..=0xEF | 0xFE => {
                let Some(&[hi, lo]) = bytes.get(pos + 2..pos + 4).and_then(|len| <&[u8; 2]>::try_from(len).ok()) else {
                    return false;
                };
                let length = usize::from(u16::from_be_bytes([hi, lo]));
                if length < 2 {
                    return false;
                }
                pos += 2 + length;
            }
            _ => return false,
        }
    }
    false
}

/// Return supported extensions in the same registry used by [`format_for`].
pub fn supported_extensions() -> Vec<&'static str> {
    CAPABILITIES.iter().flat_map(|capability| capability.extensions.iter().copied()).collect()
}

/// Raw detected kinds routed to one reader family, for app open-dialog and capability adapters.
pub fn supported_formats(format: ImportFormat) -> &'static [craft_file_formats::Format] {
    CAPABILITIES.iter().find(|capability| capability.format == format).map_or(&[], |capability| capability.detected_formats)
}

/// Whether the registry has a writer for an extension.
pub fn supports_write_extension(extension: &str) -> bool {
    let extension = extension.trim_start_matches('.');
    CAPABILITIES.iter().any(|capability| capability.write_extensions.iter().any(|candidate| candidate.eq_ignore_ascii_case(extension)))
}

/// Whether a family has at least one output writer in the shared registry.
pub fn supports_writer(format: ImportFormat) -> bool {
    CAPABILITIES.iter().find(|capability| capability.format == format).is_some_and(|capability| !capability.write_extensions.is_empty())
}

/// Detect, select a reader, and decode the input into a neutral vector scene or RGBA image.
pub fn import(name: &str, bytes: &[u8], limits: Limits) -> Result<Imported, Error> {
    if bytes.len() > limits.max_input_bytes {
        return Err(Error::InputLimit { size: bytes.len(), limit: limits.max_input_bytes });
    }
    let format = format_for(name, bytes).ok_or(Error::Unsupported)?;
    let imported = match format {
        ImportFormat::Svg | ImportFormat::Svgz => import_svg(name, bytes, format, limits),
        ImportFormat::Dxf => import_dxf(bytes, format, limits),
        ImportFormat::Pdf => import_pdf(bytes, format, limits),
        ImportFormat::Eps => import_eps(bytes, format, limits),
        ImportFormat::Raster => import_raster(bytes, format, limits),
        ImportFormat::Embroidery => import_embroidery(name, bytes, format, limits),
        ImportFormat::Metafile => import_metafile(bytes, format, limits),
    }?;
    if let Imported::Vector(scene) = &imported
        && (!(scene.width_mm.is_finite() && scene.height_mm.is_finite() && scene.width_mm > 0.0 && scene.height_mm > 0.0)
            || scene.shapes.iter().any(|shape| !path_is_finite(&shape.path)))
    {
        return Err(Error::InvalidGeometry);
    }
    Ok(imported)
}

#[derive(Debug, Clone, Default)]
struct SvgTag {
    data_kind: Option<String>,
    class: Option<String>,
}

impl craft_svg::paths::Kind for SvgTag {
    const PROPERTIES: &'static [&'static str] = &["data-kind"];

    fn of(style: &craft_svg::paths::StyleMap, class: &str) -> Option<Self> {
        let data_kind = style.get("data-kind").cloned();
        let class = (!class.is_empty()).then(|| class.to_owned());
        (data_kind.is_some() || class.is_some()).then_some(Self { data_kind, class })
    }
}

fn import_svg(name: &str, bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let text = craft_svg::svgz::text(bytes, limits.max_input_bytes).map_err(|error| Error::Decode(error.to_string()))?;
    let imported = craft_svg::paths::import::<SvgTag>(&text, name).map_err(|error| Error::Decode(error.to_string()))?;
    if imported.shapes.len() > limits.max_shapes {
        return Err(Error::ShapeLimit);
    }
    let mut shapes = Vec::with_capacity(imported.shapes.len());
    for shape in &imported.shapes {
        let path = imported.clipped_path(shape).map_err(|error| Error::Decode(error.to_string()))?;
        shapes.push(SceneShape {
            path,
            tag: shape.kind.data_kind.clone(),
            class: shape.kind.class.clone(),
            stroke: shape.stroke.clone(),
            stroke_rgb: shape.stroke.as_deref().and_then(|value| craft_svg::color::parse_color(value).ok()).map(|color| [color.r, color.g, color.b]),
            layer: shape.layer.clone(),
        });
    }
    Ok(Imported::Vector(VectorScene {
        format,
        width_mm: imported.width_mm,
        height_mm: imported.height_mm,
        shapes,
        warnings: imported.warnings,
        dropped_warnings: imported.dropped_warnings,
    }))
}

/// A distinct colour for thread block `index` (hues a golden angle apart), since stitch files
/// name their threads by vendor palette entries this reader does not carry.
fn thread_colour(index: usize) -> [u8; 3] {
    let hue = (index as f64 * 137.508).rem_euclid(360.0) / 60.0;
    let (s, v) = (0.75, 0.85);
    let c = v * s;
    let x = c * (1.0 - (hue.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match hue as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let channel = |value: f64| ((value + v - c) * 255.0).round().clamp(0.0, 255.0) as u8;
    [channel(r), channel(g), channel(b)]
}

fn import_embroidery(name: &str, bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let kind = craft_embroidery::Format::detect(name, bytes).ok_or(Error::Unsupported)?;
    let design = craft_embroidery::read(kind, bytes).map_err(|error| Error::Decode(error.to_string()))?;
    if design.runs.len() > limits.max_shapes {
        return Err(Error::ShapeLimit);
    }
    let bounds = design
        .runs
        .iter()
        .flat_map(|run| run.points.iter())
        .fold(None::<kurbo::Rect>, |acc, p| Some(acc.map_or(kurbo::Rect::from_points(*p, *p), |r| r.union_pt(*p))));
    let Some(bounds) = bounds else {
        return Err(Error::Decode("the stitch file has no stitches".into()));
    };
    let to_origin = Affine::translate((-bounds.x0, -bounds.y0));
    let shapes = design
        .runs
        .iter()
        .map(|run| SceneShape {
            path: to_origin * run.path(),
            tag: None,
            class: None,
            stroke: None,
            stroke_rgb: Some(thread_colour(run.colour)),
            layer: Some(format!("Thread {}", run.colour + 1)),
        })
        .collect();
    Ok(Imported::Vector(VectorScene {
        format,
        width_mm: bounds.width().max(1.0),
        height_mm: bounds.height().max(1.0),
        shapes,
        warnings: vec!["Thread colours are not read from stitch files; generated colours are shown.".to_string()],
        dropped_warnings: 0,
    }))
}

fn import_dxf(bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let imported = craft_dxf::paths::import(bytes).map_err(|error| Error::Decode(error.to_string()))?;
    if imported.paths.len() > limits.max_shapes {
        return Err(Error::ShapeLimit);
    }
    let (width_mm, height_mm, transform) = match imported.bounds {
        Some(bounds) => (
            (bounds.width() * imported.unit_to_mm).max(1.0),
            (bounds.height() * imported.unit_to_mm).max(1.0),
            Affine::new([imported.unit_to_mm, 0.0, 0.0, -imported.unit_to_mm, -bounds.x0 * imported.unit_to_mm, bounds.y1 * imported.unit_to_mm]),
        ),
        None => (100.0, 150.0, Affine::IDENTITY),
    };
    let shapes = imported
        .paths
        .into_iter()
        .map(|path| SceneShape { path: transform * path, tag: None, class: None, stroke: None, stroke_rgb: None, layer: None })
        .collect();
    Ok(Imported::Vector(VectorScene { format, width_mm, height_mm, shapes, warnings: imported.warnings, dropped_warnings: 0 }))
}

/// A PDF page drawn as a picture at `dpi`, over white: everything on it (images, text, fills),
/// for an app that places the page as an image instead of reading its vector paths. Bounded by
/// `limits` (input size and raster size); `dpi` is 1–1200.
pub fn render_pdf_page(bytes: &[u8], page: usize, dpi: f64, limits: Limits) -> Result<RasterImage, Error> {
    if bytes.len() > limits.max_input_bytes {
        return Err(Error::InputLimit { size: bytes.len(), limit: limits.max_input_bytes });
    }
    if !(dpi.is_finite() && (1.0..=1200.0).contains(&dpi)) {
        return Err(Error::Decode(format!("dpi {dpi} is outside 1–1200")));
    }
    let doc = craft_pdf::open_slice(bytes, None).map_err(|error| Error::Decode(error.to_string()))?;
    let pages = doc.pages();
    let page = pages.get(page).ok_or_else(|| Error::Decode(format!("the PDF has no page {}", page as u128 + 1)))?;
    // In 1/72..=1200/72, so the cast keeps its value.
    let scale = (dpi / 72.0) as f32;
    let options = craft_pdf::raster::Options { scale: [scale, scale], background: [255; 4], ..Default::default() };
    let [width, height] = craft_pdf::raster::dimensions(page, &options).map_err(|error| Error::Decode(error.to_string()))?;
    let pixels = u64::from(width) * u64::from(height);
    if width == 0
        || height == 0
        || width > limits.max_raster_width
        || height > limits.max_raster_height
        || pixels > limits.max_raster_pixels
        || pixels.saturating_mul(4) > limits.max_raster_alloc_bytes
    {
        return Err(Error::Decode(format!("a {width} × {height} pixel page is outside the raster limits")));
    }
    let raster =
        craft_pdf::raster::render(page, &craft_pdf::raster::RenderCache::new(), &craft_pdf::interpret::InterpreterSettings::default(), &options)
            .map_err(|error| Error::Decode(error.to_string()))?;
    // Opaque over the white background, so premultiplied and straight alpha agree.
    Ok(RasterImage {
        format: ImportFormat::Pdf,
        width: raster.width,
        height: raster.height,
        rgba: raster.bytes().to_vec(),
        dpi: Some((dpi as f32, dpi as f32)),
    })
}

fn import_pdf(bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let imported = craft_pdf::paths::import_page(
        bytes,
        0,
        craft_pdf::paths::Limits { max_input_bytes: limits.max_input_bytes, max_paths: limits.max_shapes, ..Default::default() },
    )
    .map_err(|error| Error::Decode(error.to_string()))?;
    let page = imported.pages.into_iter().next().ok_or_else(|| Error::Decode("PDF has no pages".into()))?;
    let bounds = page.crop_box;
    let mut warnings = imported.warnings;
    if page.omitted_text > 0 || page.omitted_images > 0 {
        warnings.push(format!("PDF omitted {} text and {} image items", page.omitted_text, page.omitted_images));
    }
    let shapes = page
        .paths
        .into_iter()
        .map(|path| SceneShape { path: Affine::scale(MM_PER_PT) * path, tag: None, class: None, stroke: None, stroke_rgb: None, layer: None })
        .collect();
    Ok(Imported::Vector(VectorScene {
        format,
        width_mm: bounds.width() * MM_PER_PT,
        height_mm: bounds.height() * MM_PER_PT,
        shapes,
        warnings,
        dropped_warnings: 0,
    }))
}

fn import_eps(bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let imported = craft_eps::paths::import(
        bytes,
        craft_eps::paths::Limits { max_input_bytes: limits.max_input_bytes, max_paths: limits.max_shapes, ..Default::default() },
    )
    .map_err(|error| Error::Decode(error.to_string()))?;
    let bounds = imported.page_bounds;
    let transform = Affine::scale(MM_PER_PT);
    let mut warnings = imported.warnings;
    if imported.preview_fallback {
        warnings.push("embedded raster preview was not imported as paths".into());
    }
    let shapes = imported
        .paths
        .into_iter()
        .map(|path| SceneShape { path: transform * path, tag: None, class: None, stroke: None, stroke_rgb: None, layer: None })
        .collect();
    Ok(Imported::Vector(VectorScene {
        format,
        width_mm: (bounds.width() * MM_PER_PT).max(1.0),
        height_mm: (bounds.height() * MM_PER_PT).max(1.0),
        shapes,
        warnings,
        dropped_warnings: 0,
    }))
}

/// Millimetres per picture unit, across and down, and whether the file gives that scale. A
/// placeable WMF and an EMF with a frame are in points. The scales for other files are the ones
/// VectorCraft applies.
fn metafile_unit_mm(bytes: &[u8]) -> ((f64, f64), bool) {
    const MM_PER_INCH: f64 = 25.4;
    let square = |mm: f64| (mm, mm);
    match craft_metafile::unit_facts(bytes) {
        // A placeable header with no units per inch is played at the reader's default.
        Some(UnitFacts::WmfPlaceableFrame) => (square(MM_PER_PT), bytes.get(14..16) != Some(&[0, 0][..])),
        Some(UnitFacts::Emf { has_frame: true, device: Some(_) }) => (square(MM_PER_PT), true),
        // Logical units: the header's units per inch, else twips.
        Some(UnitFacts::WmfLogical { units_per_inch }) => (square(MM_PER_INCH / units_per_inch.map_or(1440.0, f64::from)), false),
        // No frame: device pixels of the size the header gives the device.
        Some(UnitFacts::Emf { device: Some(device), .. }) => {
            let (width, height) = match device.physical_size {
                EmfPhysicalSize::Micrometres(w, h) => (f64::from(w) / 1000.0, f64::from(h) / 1000.0),
                EmfPhysicalSize::Millimetres(w, h) => (f64::from(w), f64::from(h)),
            };
            ((width / f64::from(device.pixels.0), height / f64::from(device.pixels.1)), true)
        }
        // The reader plays metric map modes at 96 pixels an inch, so this scale is exact.
        Some(UnitFacts::WmfMetricMap) => (square(MM_PER_INCH / 96.0), true),
        // Nothing is said: 96 pixels an inch.
        _ => (square(MM_PER_INCH / 96.0), false),
    }
}

/// `path` as a metafile fills it: every figure closed, without a last line back to its start,
/// which closing draws anyway.
fn closed_figures(path: &BezPath) -> BezPath {
    let mut out = Vec::with_capacity(path.elements().len() + 1);
    let mut start = None;
    for &element in path.elements() {
        match element {
            PathEl::MoveTo(point) => {
                close_figure(&mut out, start.replace(point));
                out.push(element);
            }
            PathEl::ClosePath => close_figure(&mut out, start.take()),
            _ => out.push(element),
        }
    }
    close_figure(&mut out, start);
    BezPath::from_vec(out)
}

/// Closes the figure at the end of `elements`, which began at `start`; `None` when none is open.
fn close_figure(elements: &mut Vec<PathEl>, start: Option<Point>) {
    let Some(start) = start else { return };
    if elements.last() == Some(&PathEl::LineTo(start)) {
        elements.pop();
    }
    if !matches!(elements.last(), Some(PathEl::MoveTo(_))) {
        elements.push(PathEl::ClosePath);
    }
}

/// Whether `item` is the box an opaque text record fills behind its string: a fill-only rectangle
/// in the background colour of the text that follows it.
fn is_text_box(item: &Item, next: Option<&Item>) -> bool {
    let (Item::Path { segs, fill: Some(fill), stroke: None, .. }, Some(Item::Text(text))) = (item, next) else {
        return false;
    };
    let &[Seg::Move(ax, ay), Seg::Line(bx, by), Seg::Line(cx, cy), Seg::Line(dx, dy), Seg::Close] = segs.as_slice() else {
        return false;
    };
    // A rectangle stays a parallelogram under the file's transforms: its diagonals share a middle.
    let slack = 1e-3 * (1.0 + (cx - ax).abs() + (cy - ay).abs());
    text.background == Some(*fill) && (ax + cx - bx - dx).abs() <= slack && (ay + cy - by - dy).abs() <= slack
}

/// What the reader itself reports as left out of a metafile.
fn metafile_warnings(bytes: &[u8], picture: &Picture) -> Vec<String> {
    let mut warnings = Vec::new();
    if picture.skipped_records > 0 {
        warnings.push(format!("Records of unknown types left out: {}", picture.skipped_records));
    }
    if picture.unplayed_raster_ops > 0 {
        warnings.push(format!("Raster operations not applied: {}", picture.unplayed_raster_ops));
    }
    if picture.truncated {
        warnings.push("Reading stopped at a limit, so the drawing is incomplete.".to_string());
    }
    if craft_metafile::sniff(bytes).is_some_and(|kind| craft_metafile::ends_early(bytes, kind)) {
        warnings.push("The file ends early; what it held was imported.".to_string());
    }
    warnings
}

fn import_metafile(bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let picture = craft_metafile::parse(bytes).map_err(|error| Error::Decode(error.to_string()))?;
    if !picture.has_size() {
        return Err(Error::Decode("the metafile has no drawing that can be read".into()));
    }
    let ((sx, sy), scale_given) = metafile_unit_mm(bytes);
    let to_mm = Affine::scale_non_uniform(sx, sy);
    let mut shapes: Vec<SceneShape> = Vec::new();
    let (mut texts, mut images) = (0u64, u64::from(picture.dropped_images));
    let (mut patterns, mut clipped) = (false, picture.ignored_clips > 0);
    let mut last_filled = false;
    for (index, item) in picture.items.iter().enumerate() {
        if is_text_box(item, picture.items.get(index + 1)) {
            continue;
        }
        let (segs, filled, stroke_rgb, region, clips) = match item {
            Item::Path { segs, fill, stroke, region, clips, .. } => (segs, fill.is_some(), stroke.map(|([r, g, b, _], _)| [r, g, b]), region, clips),
            Item::Pattern { segs, region, clips, .. } => {
                patterns = true;
                (segs, true, None, region, clips)
            }
            Item::Bitmap { .. } => {
                images += 1;
                continue;
            }
            Item::Text(_) => {
                texts += 1;
                continue;
            }
        };
        clipped |= region.is_some() || !clips.is_empty();
        let path = to_mm * craft_metafile::bez_path(segs);
        let closed = closed_figures(&path);
        // A fill and its outline are often painted one after the other, in either order, and the
        // outline may repeat the first point instead of closing: one shape, not two cuts.
        if let Some(last) = shapes.last_mut() {
            let either_filled = filled || last_filled;
            let same = if either_filled { closed_figures(&last.path) == closed } else { last.path == path };
            if same {
                if either_filled {
                    last.path = closed;
                    last_filled = true;
                }
                last.stroke_rgb = stroke_rgb.or(last.stroke_rgb);
                continue;
            }
        }
        if shapes.len() >= limits.max_shapes {
            return Err(Error::ShapeLimit);
        }
        let path = if filled { closed } else { path };
        shapes.push(SceneShape { path, tag: None, class: None, stroke: None, stroke_rgb, layer: None });
        last_filled = filled;
    }
    let mut warnings = metafile_warnings(bytes, &picture);
    if !scale_given {
        warnings.push("The file states no physical size; a usual scale was used, so check the size.".to_string());
    }
    if texts > 0 {
        warnings.push(format!("Text items left out (text needs a font): {texts}"));
    }
    if images > 0 {
        warnings.push(format!("Images left out: {images}"));
    }
    if patterns {
        warnings.push("Pattern and hatch fills were imported as outlines.".to_string());
    }
    if clipped {
        warnings.push("Clipping is not applied: clipped shapes are imported whole.".to_string());
    }
    Ok(Imported::Vector(VectorScene {
        format,
        width_mm: f64::from(picture.width) * sx,
        height_mm: f64::from(picture.height) * sy,
        shapes,
        warnings,
        dropped_warnings: 0,
    }))
}

fn import_raster(bytes: &[u8], format: ImportFormat, limits: Limits) -> Result<Imported, Error> {
    let (rgba, dpi) = craft_raster_codecs::common::decode_rgba_with_dpi(
        bytes,
        craft_raster_codecs::common::DecodeLimits {
            max_file_bytes: limits.max_input_bytes,
            max_width: limits.max_raster_width,
            max_height: limits.max_raster_height,
            max_pixels: limits.max_raster_pixels,
            max_alloc_bytes: limits.max_raster_alloc_bytes,
        },
    )
    .map_err(|error| Error::Decode(error.to_string()))?;
    let (width, height) = rgba.dimensions();
    Ok(Imported::Raster(RasterImage { format, width, height, rgba: rgba.into_raw(), dpi }))
}

fn path_is_finite(path: &BezPath) -> bool {
    path.elements().iter().all(|element| {
        let finite = |point: Point| point.x.is_finite() && point.y.is_finite();
        match *element {
            PathEl::MoveTo(point) | PathEl::LineTo(point) => finite(point),
            PathEl::QuadTo(a, b) => finite(a) && finite(b),
            PathEl::CurveTo(a, b, c) => finite(a) && finite(b) && finite(c),
            PathEl::ClosePath => true,
        }
    })
}

#[cfg(test)]
mod format_tests {

    #[test]
    fn embroidery_files_import_as_stitch_runs_per_thread() {
        // An EXP file: two stitches, a colour change, two more.
        let exp = [100u8, 0, 0, 100, 0x80, 0x01, 0, 0, 50, 0, 50, 0];
        let Imported::Vector(scene) = import("rose.exp", &exp, Limits::default()).unwrap() else { panic!("a vector scene") };
        assert_eq!(scene.format, ImportFormat::Embroidery);
        assert_eq!(scene.shapes.len(), 2);
        assert_eq!(scene.shapes[0].layer.as_deref(), Some("Thread 1"));
        assert_eq!(scene.shapes[1].layer.as_deref(), Some("Thread 2"));
        assert_ne!(scene.shapes[0].stroke_rgb, scene.shapes[1].stroke_rgb);
        assert!((scene.width_mm - 20.0).abs() < 1e-9, "{}", scene.width_mm);
        assert!(!scene.warnings.is_empty(), "generated thread colours are reported");
        // A PES file is recognised by its signature whatever its name, and imports.
        let mut pes = b"#PES0001".to_vec();
        pes.extend_from_slice(&12u32.to_le_bytes());
        pes.resize(12 + 528, 0);
        pes.extend_from_slice(&[10, 0x7B, 20, 0x7B, 0xFF, 0x00]);
        assert_eq!(format_for("design.bin", &pes), Some(ImportFormat::Embroidery));
        let Imported::Vector(scene) = import("design.pes", &pes, Limits::default()).unwrap() else { panic!("a vector scene") };
        assert_eq!(scene.format, ImportFormat::Embroidery);
        assert_eq!(scene.shapes.len(), 1);
        // A DST whose first record ends the design has nothing to import.
        let mut empty = vec![b' '; 512];
        empty.extend_from_slice(&[0, 0, 0xF3]);
        assert!(matches!(import("empty.dst", &empty, Limits::default()), Err(Error::Decode(_))));
    }

    #[test]
    fn stitch_extensions_do_not_take_files_with_other_signatures() {
        // A JPEG-LS start (SOI, then SOF55) named like an EXP file stays a raster image.
        assert_eq!(format_for("scan.exp", &[0xFF, 0xD8, 0xFF, 0xF7, 0, 0]), Some(ImportFormat::Raster));
        // EXP stitch data whose first stitch is (0x42, 0x4D), "BM", is still a stitch file.
        assert_eq!(format_for("rose.exp", &[b'B', b'M', 10, 0, 10, 0]), Some(ImportFormat::Embroidery));
        let mut bmp = b"BM".to_vec();
        bmp.resize(14, 0);
        bmp.extend_from_slice(&40u32.to_le_bytes());
        assert_eq!(format_for("scan.exp", &bmp), Some(ImportFormat::Raster));
        // First stitches that spell "%!", "8BPS" or a TIFF header are still stitch data...
        assert_eq!(format_for("rose.exp", &[b'%', b'!', 10, 0, 10, 0]), Some(ImportFormat::Embroidery));
        assert_eq!(format_for("rose.dst", b"8BPS\x0a\x00\x0a\x00"), Some(ImportFormat::Embroidery));
        assert_eq!(format_for("rose.jef", b"II*\0\x0a\x00\x0a\x00"), Some(ImportFormat::Embroidery));
        assert_eq!(format_for("rose.exp", &[0xFF, 0xD8, 0xFF, 0x20, 10, 10]), Some(ImportFormat::Embroidery));
        assert_eq!(format_for("rose.exp", b"\0\xffKA\x0a\x00\x0a\x00"), Some(ImportFormat::Embroidery));
        assert_eq!(format_for("rose.exp", &[0x76, 0x2f, 0x31, 0x01, 10, 0, 10, 0]), Some(ImportFormat::Embroidery));
        // So is the key of a placeable WMF without the header that follows it.
        assert_eq!(format_for("rose.exp", &[0xD7, 0xCD, 0xC6, 0x9A]), Some(ImportFormat::Embroidery));
        // ...while a real JPEG (segments leading to a scan) and a real PostScript header keep their reader.
        assert_eq!(format_for("scan.exp", &[0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 0xFF, 0xDA, 0, 2]), Some(ImportFormat::Raster));
        assert_eq!(format_for("figure.exp", b"%!PS-Adobe-3.0 EPSF-3.0\n"), Some(ImportFormat::Eps));
    }

    #[test]
    fn a_pdf_page_renders_as_a_picture_of_everything_on_it() {
        // A 50 × 50 mm page with a filled red square from 10 to 30 mm.
        let mut square = kurbo::BezPath::new();
        square.move_to((10.0, 10.0));
        square.line_to((30.0, 10.0));
        square.line_to((30.0, 30.0));
        square.line_to((10.0, 30.0));
        square.close_path();
        let pdf = crate::write::write_pdf_pages(&[crate::write::PdfPage {
            width_mm: 50.0,
            height_mm: 50.0,
            view_box: [0.0, 0.0, 50.0, 50.0],
            paths: vec![crate::write::PdfPath { path: square, color_rgb: [255, 0, 0], stroke_width_mm: None }],
            images: vec![],
        }])
        .unwrap();
        let image = render_pdf_page(&pdf, 0, 72.0, Limits::default()).unwrap();
        // 50 mm at 72 dpi is about 142 px.
        assert!((140..=143).contains(&image.width), "{}", image.width);
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        let at = |x_mm: f64, y_mm: f64| {
            let (x, y) = ((x_mm / 25.4 * 72.0) as u32, (y_mm / 25.4 * 72.0) as u32);
            let i = ((y * image.width + x) * 4) as usize;
            [image.rgba[i], image.rgba[i + 1], image.rgba[i + 2]]
        };
        assert_eq!(at(20.0, 20.0), [255, 0, 0], "the square");
        assert_eq!(at(40.0, 40.0), [255, 255, 255], "the white page");
        assert!(render_pdf_page(&pdf, 3, 72.0, Limits::default()).is_err(), "no such page");
        let Err(Error::Decode(message)) = render_pdf_page(&pdf, usize::MAX, 72.0, Limits::default()) else {
            panic!("the last possible page index is an error");
        };
        assert_eq!(message, format!("the PDF has no page {}", usize::MAX as u128 + 1));
        assert!(render_pdf_page(&pdf, 0, f64::NAN, Limits::default()).is_err());
        let tight = Limits { max_raster_pixels: 100, ..Limits::default() };
        assert!(render_pdf_page(&pdf, 0, 72.0, tight).is_err(), "over the raster limit");
    }

    use super::*;

    #[test]
    fn windows_metafiles_import_as_paths_at_their_physical_size() {
        use craft_metafile::write::{self, Image, Op, Pen};
        use craft_metafile::{Cap, Join};
        use kurbo::Shape;

        // A 1 × 0.5 inch picture: a square filled, then outlined back to its first point; a
        // triangle outlined, then filled; and an image.
        let outline = |points: &[(f64, f64)]| {
            let mut path = kurbo::BezPath::new();
            for (index, &point) in points.iter().enumerate() {
                if index == 0 { path.move_to(point) } else { path.line_to(point) }
            }
            path
        };
        let square = outline(&[(9.0, 9.0), (27.0, 9.0), (27.0, 27.0), (9.0, 27.0)]);
        let closing_square = outline(&[(9.0, 9.0), (27.0, 9.0), (27.0, 27.0), (9.0, 27.0), (9.0, 9.0)]);
        let triangle = outline(&[(58.0, 9.0), (68.0, 9.0), (63.0, 27.0)]);
        let closing_triangle = outline(&[(58.0, 9.0), (68.0, 9.0), (63.0, 27.0), (58.0, 9.0)]);
        let pen = Pen { rgb: [255, 0, 0], width: 1.0, cap: Cap::Round, join: Join::Round, miter: 10.0, dash: None };
        let image = std::sync::Arc::new(Image { width: 2, height: 2, rgba: vec![255; 16] });
        let ops = [
            Op::Fill { path: square, even_odd: false, rgb: [0, 0, 255] },
            Op::Stroke { path: closing_square, pen: pen.clone() },
            Op::Stroke { path: closing_triangle, pen },
            Op::Fill { path: triangle, even_odd: false, rgb: [0, 0, 255] },
            Op::Image { image, xf: Affine::translate((40.0, 9.0)) * Affine::scale(8.0), opacity: 1.0 },
        ];
        let page = kurbo::Rect::new(0.0, 0.0, 72.0, 36.0);
        let emf = write::emf(&ops, page, "test", "square").unwrap();
        let wmf = write::wmf(&ops, page).unwrap().bytes;
        // The same WMF without its 22-byte placeable header states no size.
        let plain = wmf[22..].to_vec();
        // Nor does one whose placeable header has no units per inch.
        let mut no_inch = wmf.clone();
        no_inch[14..16].fill(0);
        let Imported::Vector(scene) = import("drawing.wmf", &no_inch, Limits::default()).unwrap() else { panic!("a vector scene") };
        assert!(scene.warnings.iter().any(|warning| warning.contains("physical size")), "{:?}", scene.warnings);
        for (bytes, sized) in [(emf, true), (wmf, true), (plain, false)] {
            assert_eq!(format_for("drawing.bin", &bytes), Some(ImportFormat::Metafile));
            // A stitch extension only takes the plain WMF, whose header is too short to tell.
            let named_as_stitches = if sized { ImportFormat::Metafile } else { ImportFormat::Embroidery };
            assert_eq!(format_for("drawing.exp", &bytes), Some(named_as_stitches));
            let Imported::Vector(scene) = import("drawing.bin", &bytes, Limits::default()).unwrap() else { panic!("a vector scene") };
            assert!((scene.width_mm - 25.4).abs() < 0.1 && (scene.height_mm - 12.7).abs() < 0.1, "{} {}", scene.width_mm, scene.height_mm);
            assert_eq!(scene.shapes.len(), 2, "each fill and its outline are one shape");
            for shape in &scene.shapes {
                assert_eq!(shape.stroke_rgb, Some([255, 0, 0]));
                assert_eq!(shape.path.elements().last(), Some(&PathEl::ClosePath), "filled figures are closed");
            }
            let bounds = scene.shapes[0].path.bounding_box();
            assert!((bounds.width() - 6.35).abs() < 0.1 && bounds.x1 < scene.width_mm / 2.0, "{bounds:?}");
            assert!(scene.warnings.iter().any(|warning| warning.starts_with("Images left out")), "{:?}", scene.warnings);
            assert_eq!(scene.warnings.iter().any(|warning| warning.contains("physical size")), !sized, "{:?}", scene.warnings);
        }
    }

    #[test]
    fn pdf_based_illustrator_is_routed_to_pdf_reader() {
        let bytes = b"%PDF-1.7\n/AIPrivateData";
        assert_eq!(format_for("illustration.ai", bytes), Some(ImportFormat::Pdf));
    }

    #[test]
    fn jpeg_ls_is_routed_to_the_raster_reader() {
        use craft_image_codecs::{ChannelLayout, EncodeOptions, Format, Image, encode};
        let gray: Vec<u8> = (0..6).map(|value| value * 40).collect();
        let Ok(image) = Image::from_u8(3, 2, ChannelLayout::Gray, gray.clone()) else {
            panic!("a 3 by 2 gray image");
        };
        let Ok(bytes) = encode(&image, Format::JpegLs, &EncodeOptions::default()) else {
            panic!("JPEG-LS encodes");
        };
        for name in ["scan.jls", "scan.jpg", "scan"] {
            assert_eq!(format_for(name, &bytes), Some(ImportFormat::Raster), "{name}");
            let Ok(Imported::Raster(raster)) = import(name, &bytes, Limits::default()) else {
                panic!("{name} imports as a raster image");
            };
            assert_eq!((raster.width, raster.height), (3, 2));
            let red: Vec<u8> = raster.rgba.as_chunks::<4>().0.iter().map(|pixel| pixel[0]).collect();
            assert_eq!(red, gray, "{name}");
        }
        assert!(supported_formats(ImportFormat::Raster).contains(&craft_file_formats::Format::JpegLs));
        assert!(supported_extensions().contains(&"jls"));
    }

    #[test]
    fn heif_artwork_is_advertised_and_imported_only_with_the_decoder() {
        use craft_heif::testdata::{Prop, Spec, build};
        let sample = |x, _| [if x < 16 { 30 } else { 210 }, 128, 128];
        let spec = Spec { props: vec![Prop::Nclx(1, 13, 6, true)], ..Spec::new(32, 32, &sample) };
        let bytes = build(&spec);
        for name in ["artwork.heic", "artwork.heif", "artwork.hif", "artwork"] {
            #[cfg(feature = "heif")]
            {
                assert_eq!(format_for(name, &bytes), Some(ImportFormat::Raster));
                let Ok(Imported::Raster(raster)) = import(name, &bytes, Limits::default()) else {
                    panic!("{name} imports as a raster image");
                };
                assert_eq!((raster.width, raster.height), (32, 32));
                let (rows, remainder) = raster.rgba.as_chunks::<{ 32 * 4 }>();
                assert!(remainder.is_empty());
                assert_eq!(rows.len(), 32);
                for row in rows {
                    for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
                        let level = if x < 16 { 30 } else { 210 };
                        assert_eq!(*pixel, [level, level, level, 255]);
                    }
                }
            }
            #[cfg(not(feature = "heif"))]
            {
                assert_eq!(format_for(name, &bytes), None);
                assert!(matches!(import(name, &bytes, Limits::default()), Err(Error::Unsupported)));
            }
        }
        // A picker built from the registry offers this file exactly when the reader takes it, and
        // never offers to write one.
        for extension in ["heic", "heif", "hif"] {
            let imports = import(&format!("artwork.{extension}"), &bytes, Limits::default()).is_ok();
            assert_eq!(supported_extensions().contains(&extension), imports, "{extension}");
            assert!(!supports_write_extension(extension), "{extension}");
        }
        let detected = craft_file_formats::detect("artwork", &bytes);
        assert_eq!(
            detected.is_some_and(|format| supported_formats(ImportFormat::Raster).contains(&format)),
            import("artwork", &bytes, Limits::default()).is_ok()
        );
    }

    #[test]
    fn unrouted_heif_and_avif_brands_go_by_a_raster_name() {
        let heic = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic";
        let avif = b"\0\0\0\x18ftypavif\0\0\0\0mif1avif";
        for bytes in [heic, avif] {
            for name in ["photo.jpg", "photo.png"] {
                assert_eq!(format_for(name, bytes), Some(ImportFormat::Raster), "{name}");
            }
        }
        assert_eq!(format_for("photo.avif", avif), None);
    }
}
