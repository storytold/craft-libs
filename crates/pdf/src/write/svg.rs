//! Bounded SVG parsing and vector drawing on a PDF surface.
//!
//! The parser is craft-svg's usvg, which krilla-svg draws from. Callers pass their font and
//! fallback options, while this module checks input, embedded SVGs, and output/filter budgets
//! before converting SVG to PDF drawing operations.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use craft_svg::svgz;
use craft_svg::tree::EmbeddedAllowance;
use krilla_svg::SurfaceExt;

/// The usvg of [`craft_svg::tree`]. The options of [`Document::parse`] and their font database are its types.
pub use craft_svg::tree::usvg;
/// Controls how a drawing is drawn, including whether text is embedded or outlined and the scale of
/// rasterized filters. [`Document::draw`] returns [`Error::DrawLimit`] unless `filter_scale` is positive and finite.
pub use krilla_svg::SvgSettings;

/// Resource limits for parsing SVG and drawing it to PDF.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Maximum decoded bytes in one SVG document.
    pub input_bytes: usize,
    /// Maximum SVG element and reference depth.
    pub depth: usize,
    /// Maximum XML nodes in the document. The embedded SVGs may hold as many again, all of them
    /// together.
    pub xml_nodes: u32,
    /// Maximum total decoded bytes of embedded SVGs.
    pub embedded_svg_bytes: usize,
    /// Maximum number of embedded SVG documents nested within one another.
    pub embedded_svg_depth: usize,
    /// Maximum encoded bytes retained for embedded raster images.
    pub embedded_image_bytes: usize,
    /// Maximum PDF surface area, measured in 96 dpi pixels.
    pub vector_pixels: u64,
    /// Maximum raster pixels used by filters after `filter_scale` is applied.
    pub filter_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            input_bytes: 16 * 1024 * 1024,
            depth: 64,
            xml_nodes: 100_000,
            embedded_svg_bytes: 32 * 1024 * 1024,
            embedded_svg_depth: 4,
            embedded_image_bytes: 32 * 1024 * 1024,
            vector_pixels: 256_000_000,
            filter_pixels: 256_000_000,
        }
    }
}

/// Why an SVG could not be parsed or drawn within its limits.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bounded SVG text/XML preflight refused the input.
    #[error("SVG preflight failed: {0}")]
    Preflight(String),
    /// usvg could not construct the SVG tree.
    #[error("SVG parsing failed: {0}")]
    Parse(String),
    /// The requested PDF area or filter raster exceeds its budget.
    #[error("SVG drawing exceeds the PDF area or filter budget")]
    DrawLimit,
    /// A font the database names by file (`Source::File`) could not be read within the drawing's
    /// shared 512 MiB limit ([`MAX_FONT_BYTES`](super::MAX_FONT_BYTES)) or contains invalid font
    /// data. The rest of the drawing is still drawn. Already mapped fonts (`Source::SharedFile`)
    /// and in-memory fonts (`Source::Binary`) are used as is.
    #[error("some SVG text could not be drawn because a font file is unreadable, exceeds the remaining font budget, or contains invalid font data")]
    Draw,
}

/// An SVG tree parsed within [`Limits`], ready to draw as PDF vectors.
pub struct Document {
    tree: usvg::Tree,
    limits: Limits,
    omitted_svgs: usize,
}

impl Document {
    /// Parse SVG/SVGZ bytes after bounded shared preflight. `options` controls the caller's font
    /// database, family selection, and fallback policy; its file-reading and image resolvers are
    /// replaced with a data-only resolver governed by `limits`.
    pub fn parse<'a>(bytes: &[u8], limits: Limits, mut options: usvg::Options<'a>) -> Result<Self, Error> {
        let text = svgz::text(bytes, limits.input_bytes).map_err(|e| Error::Preflight(e.to_string()))?;
        let usage = Arc::new(Usage::new(limits));
        options.image_href_resolver = image_resolver(limits, Arc::clone(&usage));
        let tree = craft_svg::tree::parse_text(&text, &shared_limits(limits), &options).map_err(|e| match e {
            craft_svg::tree::Error::Parse(message) => Error::Parse(message),
            refused => Error::Preflight(refused.to_string()),
        })?;
        Ok(Self { tree, limits, omitted_svgs: usage.svg_omitted.load(Ordering::Relaxed) })
    }

    /// How many embedded SVGs the drawing leaves out, because they are past a limit or malformed.
    /// An export tells the user about them. Images whose data URL itself can't be decoded, for
    /// example for bad base64, are left out too and are not counted.
    pub fn omitted_svgs(&self) -> usize {
        self.omitted_svgs
    }

    /// Draw the parsed tree as PDF vectors. The limits account for the destination size and the
    /// renderer's filter scale before krilla-svg allocates filter rasters.
    pub fn draw(&self, surface: &mut krilla::surface::Surface<'_>, size: krilla::geom::Size, settings: SvgSettings) -> Result<(), Error> {
        let width = f64::from(size.width());
        let height = f64::from(size.height());
        let scale = f64::from(settings.filter_scale);
        if !width.is_finite() || !height.is_finite() || !scale.is_finite() || width <= 0.0 || height <= 0.0 || scale <= 0.0 {
            return Err(Error::DrawLimit);
        }
        let area = width * height * (96.0_f64 / 72.0).powi(2);
        let filter_area = area * scale * scale;
        if !area.is_finite() || !filter_area.is_finite() || area > self.limits.vector_pixels as f64 || filter_area > self.limits.filter_pixels as f64
        {
            return Err(Error::DrawLimit);
        }
        surface.draw_svg(&self.tree, size, settings).ok_or(Error::Draw)
    }
}

/// What the embedded images of one document have used, and what is left for its embedded SVGs.
struct Usage {
    svg_bytes: AtomicUsize,
    svg_depth: AtomicUsize,
    svg_left: Mutex<EmbeddedAllowance>,
    svg_omitted: AtomicUsize,
    image_bytes: AtomicUsize,
}

impl Usage {
    fn new(limits: Limits) -> Self {
        Self {
            svg_bytes: AtomicUsize::new(0),
            svg_depth: AtomicUsize::new(0),
            svg_left: Mutex::new(EmbeddedAllowance::new(shared_limits(limits))),
            svg_omitted: AtomicUsize::new(0),
            image_bytes: AtomicUsize::new(0),
        }
    }
}

fn shared_limits(limits: Limits) -> craft_svg::tree::Limits {
    craft_svg::tree::Limits {
        bytes: limits.input_bytes,
        depth: limits.depth,
        tree_depth: limits.depth,
        refuse_entity_markup: true,
        xml_nodes: limits.xml_nodes,
        embedded_bytes: limits.embedded_svg_bytes,
        embedded_depth: limits.embedded_svg_depth,
        ..Default::default()
    }
}

fn reserve(counter: &AtomicUsize, amount: usize, limit: usize) -> bool {
    counter.try_update(Ordering::Relaxed, Ordering::Relaxed, |used| used.checked_add(amount).filter(|next| *next <= limit)).is_ok()
}

fn embedded_svg(usage: &Usage, limits: Limits, bytes: &[u8], options: &usvg::Options<'_>) -> Option<usvg::ImageKind> {
    let used = usage.svg_bytes.load(Ordering::Relaxed);
    let remaining = limits.embedded_svg_bytes.saturating_sub(used);
    let limit = remaining.min(limits.input_bytes);
    let text = svgz::text(bytes, limit).ok()?;
    // Its text counts before the checks read it, also when they refuse it.
    if !reserve(&usage.svg_bytes, text.len(), limits.embedded_svg_bytes) {
        return None;
    }
    // Unlocked again before the conversion, as an image inside this document takes from the same allowance.
    usage.svg_left.lock().unwrap_or_else(PoisonError::into_inner).check_text_for(&text, options).ok()?;
    let depth = usage.svg_depth.fetch_add(1, Ordering::Relaxed);
    if depth >= limits.embedded_svg_depth {
        usage.svg_depth.fetch_sub(1, Ordering::Relaxed);
        return None;
    }
    let parsed = usvg::Tree::from_str(&text, options).ok();
    usage.svg_depth.fetch_sub(1, Ordering::Relaxed);
    parsed.map(usvg::ImageKind::SVG)
}

/// Whether usvg takes `bytes` for a PNG, JPEG, GIF or WebP image by its first 12 bytes.
fn is_raster(bytes: &[u8]) -> bool {
    let Some(head) = bytes.get(..12) else { return false };
    let webp = head.starts_with(b"RIFF") && head.ends_with(b"WEBP");
    webp || [b"\x89PNG".as_slice(), b"\xFF\xD8\xFF", b"GIF8"].iter().any(|magic| head.starts_with(magic))
}

fn image_resolver(limits: Limits, usage: Arc<Usage>) -> usvg::ImageHrefResolver<'static> {
    let default_data = usvg::ImageHrefResolver::default_data_resolver();
    usvg::ImageHrefResolver {
        resolve_data: Box::new(move |mime, bytes, options| {
            // usvg reads plain text that is no raster image as an SVG.
            if mime == "image/svg+xml" || (mime == "text/plain" && !is_raster(&bytes)) {
                let image = embedded_svg(&usage, limits, &bytes, options);
                if image.is_none() {
                    usage.svg_omitted.fetch_add(1, Ordering::Relaxed);
                }
                return image;
            }
            if !reserve(&usage.image_bytes, bytes.len(), limits.embedded_image_bytes) {
                return None;
            }
            default_data(mime, bytes, options)
        }),
        resolve_string: Box::new(|_, _| None),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::{Document, Error, Limits, Usage, embedded_svg, shared_limits, usvg};

    #[test]
    fn a_viewbox_and_width_determine_the_height() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 200' width='50'/>";
        let drawing = Document::parse(svg, Limits::default(), usvg::Options::default()).unwrap();
        let size = drawing.tree.size();
        assert_eq!((size.width(), size.height()), (50.0, 100.0));
    }

    #[test]
    fn a_viewbox_and_height_determine_the_width() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 200' height='50'/>";
        let drawing = Document::parse(svg, Limits::default(), usvg::Options::default()).unwrap();
        let size = drawing.tree.size();
        assert_eq!((size.width(), size.height()), (25.0, 50.0));
    }

    #[test]
    fn an_embedded_svg_that_is_refused_counts_its_text() {
        let css = format!("{}{{{}}}", ["a"].repeat(2000).join(","), "b:c;".repeat(2000));
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><style>{css}</style></svg>");
        let usage = Usage::new(Limits::default());
        assert!(embedded_svg(&usage, Limits::default(), svg.as_bytes(), &usvg::Options::default()).is_none());
        assert_eq!(usage.svg_bytes.load(Ordering::Relaxed), svg.len());
    }

    #[test]
    fn embedded_svgs_share_the_node_entity_and_style_limits() {
        // Whether each of three equal documents embedded in one drawing is read.
        let read = |svg: &str, limits: Limits| {
            let usage = Usage::new(limits);
            [(); 3].map(|()| embedded_svg(&usage, limits, svg.as_bytes(), &usvg::Options::default()).is_some())
        };
        let nodes = |xml_nodes: u32| Limits { xml_nodes, ..Limits::default() };
        // Five nodes: the document, `svg` and three groups.
        let plain = "<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><g/><g/><g/></svg>";
        assert_eq!(read(plain, nodes(15)), [true, true, true]);
        assert_eq!(read(plain, nodes(14)), [true, true, false]);
        assert_eq!(read(plain, nodes(4)), [false, false, false]);

        // The entity references of each come to 6 MiB, and all of them may come to 16 MiB.
        let expanding = format!(
            "<!DOCTYPE svg [<!ENTITY a '{}'>]><svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><title>{}</title></svg>",
            "x".repeat(6 << 10),
            "&a;".repeat(1 << 10)
        );
        assert_eq!(read(&expanding, Limits::default()), [true, true, false]);

        // 1,000 rules of 1,999 declarations are 2,000,000 in all, and all of them may hold 4,000,000.
        let css = format!("{}{{{}}}", ["a"].repeat(1000).join(","), "b:c;".repeat(1999));
        let styled = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><style>{css}</style></svg>");
        assert_eq!(read(&styled, Limits::default()), [true, true, false]);
    }

    #[test]
    fn a_drawing_counts_the_embedded_svgs_it_leaves_out() {
        // Three nodes: the document, `svg` and a rectangle.
        let inner = "%3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'%3E%3Crect width='1' height='1'/%3E%3C/svg%3E";
        let image = |url: &str| format!("<image width='1' height='1' href=\"data:{url}\"/>");
        let omitted = |images: &str, xml_nodes: u32| {
            let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>{images}</svg>");
            let limits = Limits { xml_nodes, ..Limits::default() };
            Document::parse(svg.as_bytes(), limits, usvg::Options::default()).unwrap().omitted_svgs()
        };
        let declared = image(&format!("image/svg+xml,{inner}")).repeat(3);
        assert_eq!(omitted(&declared, 9), 0);
        assert_eq!(omitted(&declared, 8), 1);
        // Plain text is read as an SVG too, however far into it the root element is. The comment is a node.
        let plain = image(&format!("text/plain,%3C!--{}--%3E{inner}", "x".repeat(8192))).repeat(3);
        assert_eq!(omitted(&plain, 12), 0);
        assert_eq!(omitted(&plain, 11), 1);
        // A raster image is none of them, and a shorter text than any of those is.
        assert_eq!(omitted(&image("text/plain,GIF89a%01%00%01%00%00%00%00"), 9), 0);
        assert_eq!(omitted(&image("text/plain,GIF89a"), 9), 1);
    }

    #[test]
    fn style_sheets_past_what_the_parser_keeps_are_refused() {
        let parse = |declarations: usize, own: Option<&str>| {
            let css = format!("{}{{{}}}", ["a"].repeat(2000).join(","), "b:c;".repeat(declarations));
            let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'><style>{css}</style></svg>");
            let options = usvg::Options { style_sheet: own.map(str::to_owned), ..Default::default() };
            Document::parse(svg.as_bytes(), Limits::default(), options)
        };
        // 2,000 rules of 1,999 declarations are 4,000,000 in all, and the caller's own sheet counts with them.
        assert!(parse(1999, None).is_ok());
        assert!(matches!(parse(2000, None), Err(Error::Preflight(_))));
        assert!(matches!(parse(1999, Some("a{b:c}")), Err(Error::Preflight(_))));
    }

    #[test]
    fn the_embedded_svgs_share_the_styles_the_options_allow() {
        // Two rules with a declaration each are four parts.
        let inner = "%3Csvg xmlns='http://www.w3.org/2000/svg' width='1' height='1'%3E%3Cstyle%3Ea{b:c}a{b:c}%3C/style%3E%3C/svg%3E";
        let image = format!("<image width='1' height='1' href=\"data:image/svg+xml,{inner}\"/>");
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1' height='1'>{}</svg>", image.repeat(2));
        let omitted = |max_style_parts: usize| {
            let options = usvg::Options { max_style_parts, ..Default::default() };
            Document::parse(svg.as_bytes(), Limits::default(), options).unwrap().omitted_svgs()
        };
        assert_eq!(omitted(8), 0);
        assert_eq!(omitted(7), 1);
    }

    #[test]
    fn shared_depth_limit_also_bounds_svg_references() {
        let limits = shared_limits(Limits { depth: 7, ..Limits::default() });
        assert_eq!(limits.depth, 7);
        assert_eq!(limits.tree_depth, 7);
    }
}
