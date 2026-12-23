//! One PDF page, or one rectangle of it, as a standalone SVG document.
//!
//! Drawn through the vendored `hayro-svg`: shapes are paths, text is glyph outlines (not
//! selectable), images and shadings are embedded PNG rasters. The output size is estimated
//! before it is written, so a page that would pass [`Options::max_bytes`] is refused.

mod size;
#[cfg(test)]
mod tests;

use crate::{interpret::InterpreterSettings, syntax::page::Page};
use hayro_svg::{RenderCache, SvgRenderSettings};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Default for [`Options::max_bytes`]. hayro-svg holds the whole document in one `String`.
pub const MAX_BYTES: u64 = 256 << 20;

/// What to convert and how.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// `[x0, y0, x1, y1]` in points, origin at the top-left of the page as shown (after
    /// `/Rotate`), `x0 < x1` and `y0 < y1`. The SVG's view box is this rectangle cut to the page,
    /// and draws wholly outside it are left out. A draw that crosses the edge keeps its whole
    /// geometry under a clip, so this is not redaction. `None` converts the whole page.
    pub region: Option<[f32; 4]>,
    /// Straight-alpha sRGB background. An opaque one is drawn as the first `<rect>`.
    pub background: [u8; 4],
    /// Largest SVG, in estimated bytes, that is written. Above it the call is refused.
    /// The estimate keeps 16 bytes per distinct pattern cell, glyph and mask it meets, so a
    /// higher limit lets it read further into a page; the interpreter's content budgets still apply.
    pub max_bytes: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self { region: None, background: [255, 255, 255, 255], max_bytes: MAX_BYTES }
    }
}

/// Why a conversion failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The page's crop box is empty or not finite.
    #[error("PDF page has an empty or non-finite crop box")]
    InvalidPage,
    /// The region has a non-finite corner, or is empty or inverted.
    #[error("SVG region needs finite corners with x0 < x1 and y0 < y1")]
    InvalidRegion,
    /// Less than a hundredth of a point of the region lies on the page.
    #[error("SVG region lies outside the page")]
    RegionOffPage,
    /// The estimated SVG is larger than [`Options::max_bytes`].
    #[error("page is too complex to write as SVG within the size limit")]
    OutputLimit,
    /// A tiling pattern's box reaches over more than eight steps on a side, which the writer does
    /// not lay out (it would need a cell for each).
    #[error("a tiling pattern repeats too finely to write as SVG")]
    TilingOverlap,
    /// After this error callers must discard the document parser.
    #[error("PDF to SVG conversion failed internally")]
    BackendPanic,
}

/// Convert `page` to an SVG document. Never panics: a backend panic is [`Error::BackendPanic`].
/// The page is interpreted twice, once to estimate the size and once to write it.
pub fn page_to_svg(page: &Page<'_>, settings: &InterpreterSettings, options: &Options) -> Result<String, Error> {
    let (w, h) = page.render_dimensions();
    if !(w.is_finite() && h.is_finite()) || w < 0.5 || h < 0.5 {
        return Err(Error::InvalidPage);
    }
    let region = match options.region {
        None => None,
        Some(r) => Some(on_page(r, w, h)?),
    };
    catch_unwind(AssertUnwindSafe(|| {
        // A region is sized as its whole page, which only ever over-counts.
        if size::estimate(page, w, h, settings, options.max_bytes)? > options.max_bytes {
            return Err(Error::OutputLimit);
        }
        let render = SvgRenderSettings { bg_color: options.background };
        Ok(hayro_svg::convert_region(page, &RenderCache::new(), settings, &render, region))
    }))
    .unwrap_or(Err(Error::BackendPanic))
}

/// `r` checked and cut to the `w` × `h` page.
fn on_page(r: [f32; 4], w: f32, h: f32) -> Result<kurbo::Rect, Error> {
    let [x0, y0, x1, y1] = r;
    if !r.iter().all(|v| v.is_finite()) || !(x1 > x0 && y1 > y0) {
        return Err(Error::InvalidRegion);
    }
    let cut = kurbo::Rect::new(x0.into(), y0.into(), x1.into(), y1.into()).intersect(kurbo::Rect::new(0.0, 0.0, w.into(), h.into()));
    if cut.width() >= 0.01 && cut.height() >= 0.01 { Ok(cut) } else { Err(Error::RegionOffPage) }
}
