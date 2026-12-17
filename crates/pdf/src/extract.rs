//! Bounded extraction of a PDF page's content as a neutral page model: filled and stroked paths
//! with their paint, raster images as RGBA8 pixels, and text as lines of styled runs holding real
//! characters.
//!
//! Coordinates are page-oriented points with the y axis pointing down, `/UserUnit`, rotation and
//! the crop origin applied (as in the `paths` module). Items come in paint order, back to front.
//!
//! Left out, counted per page in [`Dropped`] and named once in [`Document::warnings`]: shadings,
//! pattern paints, soft masks, clip paths (geometry is returned unclipped), images over the pixel
//! budget or that don't decode, and text paints that aren't solid (the text is kept, in black).

mod device;
mod text;

use hayro_interpret::{InterpreterCache, InterpreterSettings, TransformExt};
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Size};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Limits for extraction. They bound the output model, not interpreter peak memory.
///
/// [`extract`] applies them to the whole document. [`extract_page`] applies the output limits
/// to the one page, but [`Limits::max_input_bytes`] to the whole file and [`Limits::max_pages`]
/// not at all.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Largest input file accepted.
    pub max_input_bytes: usize,
    /// Most pages [`extract`] accepts a document with.
    pub max_pages: usize,
    /// Most items (paths, images and text lines) returned.
    pub max_items: usize,
    /// Most path elements returned, over all paths.
    pub max_path_elements: usize,
    /// Most glyphs returned as text.
    pub max_glyphs: usize,
    /// Most bytes of text returned (UTF-8): a glyph's Unicode mapping can be any length.
    pub max_text_bytes: usize,
    /// Most image pixels returned; images past the budget are left out and counted.
    pub max_image_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_input_bytes: 64 * 1024 * 1024,
            max_pages: 1000,
            max_items: 200_000,
            max_path_elements: 2_000_000,
            max_glyphs: 2_000_000,
            max_text_bytes: 16 * 1024 * 1024,
            max_image_pixels: 64_000_000,
        }
    }
}

/// Why extraction failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The file could not be opened.
    #[error(transparent)]
    Open(#[from] crate::read::OpenError),
    /// The interpreter failed on a page.
    #[error(transparent)]
    Interpret(#[from] crate::read::ExecutionError),
    /// The document has more pages than [`Limits::max_pages`] ([`extract`] only).
    #[error("PDF contains more than {limit} pages")]
    Pages {
        /// The limit that was exceeded.
        limit: usize,
    },
    /// [`extract_page`] was asked for a page the document doesn't have.
    #[error("PDF has no page at index {index}")]
    PageIndex {
        /// The requested index.
        index: usize,
    },
    /// The output exceeds [`Limits::max_items`], [`Limits::max_path_elements`],
    /// [`Limits::max_glyphs`] or [`Limits::max_text_bytes`].
    #[error("PDF page content exceeds configured limit")]
    OutputLimit,
}

/// The pages extracted from one PDF.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Document {
    /// The pages, in document order (one page for [`extract_page`]).
    pub pages: Vec<Page>,
    /// One message per kind of content left out anywhere in the document.
    pub warnings: Vec<String>,
}

/// One page's content.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Page {
    /// The page size in points: the crop box with `/UserUnit` and rotation applied. The page
    /// spans `(0, 0)` to `(width, height)`.
    pub size: Size,
    /// The content in paint order, back to front.
    pub items: Vec<Item>,
    /// What was left out of `items`.
    pub dropped: Dropped,
}

/// Counts of the content left out of a page, or changed to fit the model.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Dropped {
    /// Paints with a shading (shading patterns and the `sh` operator).
    pub shadings: usize,
    /// Paints with a tiling pattern.
    pub patterns: usize,
    /// Soft masks, ignored: what they mask is returned unmasked.
    pub soft_masks: usize,
    /// Clip paths that may cut something drawn under them, not applied: what they clip is
    /// returned whole. A rectangle containing everything drawn under it isn't counted, but clips
    /// open at once past the 256th are counted when they are pushed.
    pub clips: usize,
    /// Images over the pixel budget or that don't decode.
    pub images: usize,
    /// Glyphs whose paint isn't a solid colour; their text is returned in black.
    pub text_paints: usize,
    /// Glyphs with no Unicode mapping, returned as U+FFFD.
    pub unmapped_glyphs: usize,
}

/// One piece of page content.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub enum Item {
    /// A filled and/or stroked path.
    Path(PathItem),
    /// A raster image.
    Image(ImageItem),
    /// A line of text.
    Text(TextLine),
}

/// A solid paint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    /// sRGB colour with straight alpha. The alpha includes the constant alpha (`ca`/`CA`) and
    /// the opacity of every enclosing transparency group.
    pub rgba: [u8; 4],
}

/// A stroke style in page space.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Stroke {
    /// Line width in points, scaled by the transform (by the square root of its determinant
    /// when the scale isn't uniform). 0 is the PDF hairline: the thinnest line a device draws.
    pub width: f64,
    /// Line cap.
    pub cap: Cap,
    /// Line join.
    pub join: Join,
    /// Miter limit, a ratio (not scaled).
    pub miter_limit: f64,
    /// Dash lengths in points, scaled as `width`; empty for a solid line.
    pub dashes: Vec<f64>,
    /// Dash phase in points, scaled as `width`.
    pub dash_offset: f64,
}

/// A path in page space. A path the PDF fills and then strokes (`B`, `b`) is one item.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct PathItem {
    /// The geometry, in page space.
    pub path: BezPath,
    /// The fill paint, if the path is filled.
    pub fill: Option<Paint>,
    /// The stroke paint and style, if the path is stroked.
    pub stroke: Option<(Paint, Stroke)>,
    /// The fill rule is even-odd (else nonzero).
    pub even_odd: bool,
}

/// A raster image.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ImageItem {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// RGBA8 pixels with straight alpha, row by row from the top, `width * height * 4` bytes.
    /// The alpha includes the image's mask and the opacity it is drawn with. A stencil mask
    /// becomes an image of its paint colour.
    pub rgba: Vec<u8>,
    /// Maps the pixel rectangle `(0, 0)` to `(width, height)` (row 0 at y = 0) into page space.
    pub xf: Affine,
}

/// A line of text: glyphs on one baseline, in the order the PDF draws them.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TextLine {
    /// The runs, in order along the baseline.
    pub runs: Vec<TextRun>,
    /// The baseline origin of the first glyph, in page space.
    pub origin: Point,
    /// The baseline direction in radians, clockwise from the page's x axis (y points down).
    pub rotation: f64,
    /// Page-space bounds, approximate: each glyph's advance by an ascent of 0.8 em and a descent
    /// of 0.2 em.
    pub bounds: Rect,
}

/// Adjacent glyphs of one line with the same font, size, paint and visibility.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct TextRun {
    /// The characters, from the font's `ToUnicode` map or its encoding. A space is inserted
    /// where the PDF leaves a gap between words without drawing a space.
    pub text: String,
    /// The font's `BaseFont` without a subset prefix (`ABCDEF+`); for a font the page's
    /// resources don't name, the name in its font program. Empty when neither is known (a Type 3
    /// font has no `BaseFont` as a rule).
    pub font_name: String,
    /// The font name, descriptor or font program marks the font bold.
    pub bold: bool,
    /// The font name, descriptor or font program marks the font italic.
    pub italic: bool,
    /// The effective size in points: the font size scaled by the text matrix and the transform.
    pub size: f64,
    /// The paint the glyphs are drawn with (the stroke paint for text that is only stroked).
    pub fill: Paint,
    /// The text paints nothing itself: rendering mode 3 (as over a scanned page) or 7 (it only
    /// clips what is painted after it).
    pub invisible: bool,
    /// How far the run's baseline lies above the line's (the first glyph's), in points: positive
    /// for a superscript, negative for a subscript.
    pub rise: f64,
}

/// Open a PDF and extract every page.
pub fn extract(bytes: &[u8], limits: Limits) -> Result<Document, Error> {
    extract_selected(bytes, limits, None)
}

/// Open a PDF and extract the page at `index` (0-based). The output limits apply to that page
/// alone and the page count isn't limited; [`Limits::max_input_bytes`] applies to the whole file.
pub fn extract_page(bytes: &[u8], index: usize, limits: Limits) -> Result<Document, Error> {
    extract_selected(bytes, limits, Some(index))
}

/// What the pages extracted so far have used of the limits.
#[derive(Default, Clone, Copy)]
struct Used {
    items: usize,
    elements: usize,
    glyphs: usize,
    text_bytes: usize,
    pixels: u64,
}

fn extract_selected(bytes: &[u8], limits: Limits, selected: Option<usize>) -> Result<Document, Error> {
    let options = crate::read::OpenOptions { max_input_bytes: limits.max_input_bytes, ..Default::default() };
    let pdf = crate::read::open_slice_with_options(bytes, None, &options)?;
    let page_count = pdf.pages().len();
    if selected.is_none() && page_count > limits.max_pages {
        return Err(Error::Pages { limit: limits.max_pages });
    }
    if let Some(index) = selected
        && index >= page_count
    {
        return Err(Error::PageIndex { index });
    }
    let cache = InterpreterCache::new();
    let truncated = Arc::new(AtomicBool::new(false));
    let truncation_flag = truncated.clone();
    let color_fallback = Arc::new(AtomicBool::new(false));
    let color_fallback_flag = color_fallback.clone();
    let malformed_indexed = Arc::new(AtomicBool::new(false));
    let malformed_indexed_flag = malformed_indexed.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |warning| {
            if matches!(warning, hayro_interpret::InterpreterWarning::ContentTruncated) {
                truncation_flag.store(true, Ordering::Relaxed);
            }
        }),
        extended_warning_sink: Arc::new(move |warning| match warning {
            hayro_interpret::ExtendedWarning::ColorFallback => color_fallback_flag.store(true, Ordering::Relaxed),
            hayro_interpret::ExtendedWarning::MalformedIndexedImage => malformed_indexed_flag.store(true, Ordering::Relaxed),
            _ => {}
        }),
        // Annotations (comments, form fields, links) aren't page content.
        render_annotations: false,
        ..InterpreterSettings::default()
    };
    let mut fonts = text::FontTable::default();
    let mut pages = Vec::with_capacity(if selected.is_some() { 1 } else { page_count });
    let mut used = Used::default();
    for (page_index, page) in pdf.pages().iter().enumerate() {
        if selected.is_some_and(|index| index != page_index) {
            continue;
        }
        fonts.scan(page.resources());
        let (width, height) = page.render_dimensions();
        let initial_transform = page.initial_transform(true).to_kurbo();
        // Clips are in device space (the page's size, origin at its top left), as the interpreter
        // intersects them with this box.
        let device_box = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let mut context = hayro_interpret::Context::new(initial_transform, device_box, &cache, pdf.xref(), settings.clone());
        let mut device = device::Collector::new(&mut fonts, limits, used);
        crate::read::interpret_page(page, &mut context, &mut device)?;
        if device.exceeded() {
            return Err(Error::OutputLimit);
        }
        let (items, dropped, page_used) = device.finish();
        used = page_used;
        pages.push(Page { size: Size::new(f64::from(width), f64::from(height)), items, dropped });
    }
    let mut warnings = warnings(&pages);
    if truncated.load(Ordering::Relaxed) {
        warnings.push("PDF content was truncated by the interpreter".into());
    }
    if color_fallback.load(Ordering::Relaxed) {
        warnings.push("a colour that could not be computed was painted in a fallback colour".into());
    }
    if malformed_indexed.load(Ordering::Relaxed) {
        warnings.push("an image with a malformed Indexed colour space was recovered or left out".into());
    }
    Ok(Document { pages, warnings })
}

fn warnings(pages: &[Page]) -> Vec<String> {
    let total = |count: fn(&Dropped) -> usize| pages.iter().map(|page| count(&page.dropped)).fold(0usize, usize::saturating_add);
    let kinds: [(usize, &str); 7] = [
        (total(|d| d.shadings), "shadings are not extracted"),
        (total(|d| d.patterns), "pattern paints are not extracted"),
        (total(|d| d.soft_masks), "soft masks are not applied"),
        (total(|d| d.clips), "clip paths are not applied to extracted content"),
        (total(|d| d.images), "images over the pixel budget or that don't decode are left out"),
        (total(|d| d.text_paints), "text painted with a pattern or shading is returned in black"),
        (total(|d| d.unmapped_glyphs), "glyphs without a Unicode mapping are returned as U+FFFD"),
    ];
    kinds.iter().filter(|(count, _)| *count > 0).map(|(count, what)| format!("{what} ({count})")).collect()
}
