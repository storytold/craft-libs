//! [`flatten_document`]: every page of a PDF flattened into one PDF.
//!
//! - Output intent: written once, the first flattened page's as [`flatten_page`] picks it (the
//!   page's own `/OutputIntents`, PDF 2.0, else the catalog's), else [`ReadOptions::fallback`]'s
//!   profile, else FOGRA39. Each page is read and its complex regions separated with its own
//!   intent; krilla writes no page-level `/OutputIntents`, so pages whose intent differs from the
//!   one written are listed in [`FlattenDocumentReport::other_intents`].
//! - Page boxes: the page is the source's visible area (CropBox within MediaBox, rotated), written
//!   as the MediaBox. TrimBox, BleedBox and ArtBox carry over, mapped onto it and clipped to it.
//! - Metadata: title, author, creation date and modification date carry over; the producer is
//!   the caller's.
//! - Version: [`FlattenDocumentOptions::version`], [`FlattenDocumentOptions::pdfx_version`]
//!   and [`FlattenDocumentOptions::pdfx_conformance`] set the header, `pdf:PDFVersion` and the
//!   PDF/X version and conformance keys. krilla has no PDF/X validator, so a caller claiming
//!   PDF/X runs its own conformance checks.
//! - Fonts: prepared per page ([`FontCache`](super::font::FontCache)); pages share a krilla font
//!   only when the font bytes are equal ([`FontMap`]).
//! - The source is opened once, and each output intent and printing condition parsed once.

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use craft_pdf::interpret::TransformExt as _;
use craft_pdf::syntax::Pdf;
use craft_pdf::syntax::object::dict::keys::{ART_BOX, BLEED_BOX, OUTPUT_INTENTS, TRIM_BOX};
use craft_pdf::syntax::object::{Array, DateTime as PdfDate, Dict, Rect as PdfRect};
use craft_pdf::syntax::page::Page;
use craft_pdf::write::backend::SerializeSettings;
use craft_pdf::write::backend::configure::PdfVersion;
use craft_pdf::write::backend::geom::{Rect as KRect, Size, Transform};
use craft_pdf::write::backend::metadata::DateTime;
use craft_pdf::write::backend::page::PageSettings;
use craft_pdf::write::backend::pdf::PdfDocument;
use craft_pdf::write::print::{self as print_settings, PrintColor};
use craft_pdf::write::{self as pdf_write, Metadata, Writer};
use craft_pdf::{OpenError, open_slice};
use kurbo::Rect;

use super::notes::PageNotes;
use super::pages::FlattenPagesOptions;
use super::pdf::{ReadColor, ReadError, ReadOptions, ReadReport, read_color, read_page_noted};
use super::policy::{PageRegions, Prepared, prepare, settings_of};
use super::process::make_picture;
use super::raster::{FlattenPageReport, Rasterizer};
use super::write::{FontMap, WriteError, write_flattened_with_strokes};
use super::{ComplexRegion, DisplayList, FlattenError, FlattenOptions, FlattenSweepLimits};
use crate::cms::CmsConversion;
use crate::plates::{self, Fallback, pdf_text};

/// How [`flatten_document`] reads, flattens and writes.
#[derive(Clone, Debug, Default)]
pub struct FlattenDocumentOptions {
    /// How the PDF interpreter reads each page.
    pub read: ReadOptions,
    /// How each page is flattened.
    pub flatten: FlattenOptions,
    /// The pages to flatten, from 0; all when `None`.
    pub pages: Option<Range<usize>>,
    /// Written as `/Producer`.
    pub producer: String,
    /// What to do with a page the interpreter cannot read.
    pub unreadable: Unreadable,
    /// The output's PDF version. Below 1.6, DeviceN spaces get no NChannel attributes; at 1.4,
    /// krilla also enforces the 1.4 implementation limits (reals, array and dictionary sizes),
    /// and a DeviceN space of more than 8 colorants is a [`WriteError::Colorants`].
    pub version: PdfVersion,
    /// The PDF/X version claimed: `/GTS_PDFXVersion` in the information dictionary and
    /// `pdfxid:GTS_PDFXVersion` in XMP. For PDF/X-1a:2003 it is `PDF/X-1:2003`. Not checked.
    pub pdfx_version: Option<String>,
    /// The PDF/X conformance level claimed, `/GTS_PDFXConformance` in the information
    /// dictionary: `PDF/X-1a:2003` for PDF/X-1a:2003. Not checked.
    pub pdfx_conformance: Option<String>,
}

/// What [`flatten_document`] does with a page the PDF interpreter fails on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unreadable {
    /// Fail with [`FlattenDocumentError::Read`].
    #[default]
    Fail,
    /// Copy the page unflattened, as a form XObject, and list it in
    /// [`FlattenDocumentReport::unflattened`]. Its transparency stays.
    Keep,
}

/// What [`flatten_document`] did.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FlattenDocumentReport {
    /// Each flattened page (from 0) and its report.
    pub pages: Vec<(usize, FlattenPageReport)>,
    /// Pages copied unflattened ([`Unreadable::Keep`]) and why they didn't read.
    pub unflattened: Vec<(usize, String)>,
    /// Pages read and separated with an output intent other than the one written.
    pub other_intents: Vec<usize>,
    /// Sums of the per-page reports in `pages`.
    pub totals: FlattenTotals,
    /// Each flattened page (from 0) and its regions, in the order of `pages`.
    pub regions: Vec<(usize, PageRegions)>,
}

/// [`FlattenDocumentReport::pages`] summed.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FlattenTotals {
    /// Top-level items cut into regions.
    pub flattened: usize,
    /// Regions rasterized, summed over pages.
    pub complex_regions: usize,
    /// Groups rasterized whole.
    pub complex_groups: usize,
    /// Raster images written for complex regions.
    pub raster_images: usize,
    /// Device pixels of those images.
    pub raster_pixels: u64,
    /// The lowest resolution a complex region was rasterized at, when one needed less than
    /// [`FlattenOptions::raster_dpi`].
    pub lowest_dpi: Option<f32>,
    /// Raster images read.
    pub images: usize,
    /// Images that failed to decode and were left out.
    pub unreadable_images: usize,
    /// Tiling pattern fills left out (see `ReadReport::dropped_tilings`).
    pub dropped_tilings: usize,
    /// Spot inks past the ink set's capacity whose tints were dropped.
    pub dropped_inks: usize,
    /// Printing annotations left out because `ReadOptions::annotations` is `false`.
    pub dropped_annotations: usize,
}

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
/// Why [`flatten_document`] failed.
pub enum FlattenDocumentError {
    #[error(transparent)]
    #[allow(missing_docs)]
    Open(#[from] OpenError),
    #[error("pages {start}..{end} are not pages of the document's {count}")]
    /// The requested page range is not within the document.
    PageRange {
        /// First requested page, from 0.
        start: usize,
        /// End of the requested range (exclusive).
        end: usize,
        /// Number of pages in the document.
        count: usize,
    },
    #[error("page {page} (from 0): {source}")]
    /// The interpreter failed on a page and [`Unreadable::Fail`] is set.
    Read {
        /// Page index, from 0.
        page: usize,
        #[allow(missing_docs)]
        source: ReadError,
    },
    #[error("page {page} (from 0): {source}")]
    /// Flattening a page failed.
    Flatten {
        /// Page index, from 0.
        page: usize,
        #[allow(missing_docs)]
        source: FlattenError,
    },
    #[error("page {page} (from 0): {source}")]
    /// Writing a flattened page failed.
    Write {
        /// Page index, from 0.
        page: usize,
        #[allow(missing_docs)]
        source: WriteError,
    },
    /// Serializing the document failed.
    #[error(transparent)]
    Serialize(#[from] pdf_write::WriteError),
}

/// `pdf` with the transparency of every page in [`FlattenDocumentOptions::pages`] flattened, as
/// one PDF. See the module docs for what carries over.
pub fn flatten_document(pdf: &[u8], opts: &FlattenDocumentOptions) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    flatten_document_with_limits(pdf, opts, &FlattenSweepLimits::default())
}

/// [`flatten_document`] with explicit sweep work and output limits.
pub fn flatten_document_with_limits(
    pdf: &[u8],
    opts: &FlattenDocumentOptions,
    limits: &FlattenSweepLimits,
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    flatten_document_with_limits_and_progress(pdf, opts, limits, &mut |_, _| {})
}

/// [`flatten_document`], calling `progress(done, total)` after each page.
pub fn flatten_document_with_progress(
    pdf: &[u8],
    opts: &FlattenDocumentOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    flatten_document_with_limits_and_progress(pdf, opts, &FlattenSweepLimits::default(), progress)
}

/// [`flatten_document_with_limits`], calling `progress(done, total)` after each page.
pub fn flatten_document_with_limits_and_progress(
    pdf: &[u8],
    opts: &FlattenDocumentOptions,
    limits: &FlattenSweepLimits,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    let doc = Arc::new(open_slice(pdf, None)?);
    let count = doc.pages().len();
    let range = opts.pages.clone().unwrap_or(0..count);
    if range.is_empty() || range.end > count {
        return Err(FlattenDocumentError::PageRange { start: range.start, end: range.end, count });
    }
    let mut colors = Colors { doc: &doc, fallback: &opts.read.fallback, cache: HashMap::new() };
    let first = colors.get(range.start)?;
    let pages: Vec<usize> = range.collect();
    write_pages(&doc, colors, &first, &pages, &FlattenPagesOptions::of_document(opts, limits), progress)
}

/// The pages `opts` lists, checked against the document's `count`.
fn listed(opts: &FlattenPagesOptions, count: usize) -> Result<Vec<usize>, FlattenDocumentError> {
    let pages = opts.pages.clone().unwrap_or_else(|| (0..count).collect());
    match pages.iter().find(|p| **p >= count) {
        Some(&page) => Err(FlattenDocumentError::PageRange { start: page, end: page.saturating_add(1), count }),
        None if pages.is_empty() => Err(FlattenDocumentError::PageRange { start: 0, end: 0, count }),
        None => Ok(pages),
    }
}

/// [`flatten_pages`](super::flatten_pages).
pub(super) fn flatten_listed(
    pdf: &[u8],
    opts: &FlattenPagesOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    let doc = Arc::new(open_slice(pdf, None)?);
    let pages = listed(opts, doc.pages().len())?;
    let mut colors = Colors { doc: &doc, fallback: &opts.read.fallback, cache: HashMap::new() };
    let first = colors.get(pages.first().copied().unwrap_or_default())?;
    write_pages(&doc, colors, &first, &pages, opts, progress)
}

/// [`analyze_pages`](super::analyze_pages).
pub(super) fn analyze_listed(
    pdf: &[u8],
    opts: &FlattenPagesOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<FlattenDocumentReport, FlattenDocumentError> {
    let doc = open_slice(pdf, None)?;
    let pages = listed(opts, doc.pages().len())?;
    let mut colors = Colors { doc: &doc, fallback: &opts.read.fallback, cache: HashMap::new() };
    let first = colors.get(pages.first().copied().unwrap_or_default())?;
    let mut report = FlattenDocumentReport::default();
    for (done, &page) in pages.iter().enumerate() {
        let color = colors.get(page)?;
        report.intent(page, &color, &first);
        match cut_page(&doc, page, opts, &color) {
            Ok(CutPage { read, prepared, .. }) => {
                report.pages.push((page, FlattenPageReport { read, flatten: prepared.flat.report, raster: Default::default() }));
                report.regions.push((page, prepared.regions));
            }
            Err(FlattenDocumentError::Read { source, .. }) if opts.unreadable == Unreadable::Keep => {
                report.unflattened.push((page, source.to_string()))
            }
            Err(e) => return Err(e),
        }
        progress(done + 1, pages.len());
    }
    report.totals = totals(&report.pages);
    Ok(report)
}

/// A page read and cut, before its pictures are made.
struct CutPage {
    list: DisplayList,
    notes: PageNotes,
    read: ReadReport,
    prepared: Prepared,
}

fn cut_page(doc: &Pdf, page: usize, opts: &FlattenPagesOptions, color: &PageColor) -> Result<CutPage, FlattenDocumentError> {
    let settings = settings_of(page, &opts.settings, &opts.per_page);
    let sampled;
    let read = match settings.gradient() {
        Some(raster_dpi) => {
            sampled = ReadOptions { raster_dpi, ..opts.read.clone() };
            &sampled
        }
        None => &opts.read,
    };
    let (list, read, notes) = read_page_noted(doc, page, read, color.read.clone(), &opts.limits, settings.keep_strokes)
        .map_err(|source| FlattenDocumentError::Read { page, source })?;
    let prepared =
        prepare(&list, &notes, settings, opts.version, &color.cms, &opts.limits).map_err(|source| FlattenDocumentError::Flatten { page, source })?;
    Ok(CutPage { list, notes, read, prepared })
}

/// Flattens `pages` of `doc` into one PDF with the output intent of `first`.
fn write_pages(
    doc: &Arc<Pdf>,
    mut colors: Colors<'_>,
    first: &Rc<PageColor>,
    pages: &[usize],
    opts: &FlattenPagesOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    let mut report = FlattenDocumentReport::default();
    // The page being written, to name it when krilla panics.
    let current = Cell::new(None);
    let written = pdf_write::guard(|| {
        let settings = SerializeSettings {
            configuration: pdf_write::configuration(opts.version, None)?,
            pdfx_version: opts.pdfx_version.clone(),
            pdfx_conformance: opts.pdfx_conformance.clone(),
            ..first.settings.clone()
        };
        let mut writer = Writer::new(settings, metadata(doc, &opts.producer));
        let mut fonts = FontMap::new();
        let mut source = None;
        let total = pages.len();
        for (done, &page) in pages.iter().enumerate() {
            current.set(Some(page));
            let color = colors.get(page)?;
            report.intent(page, &color, first);
            let p = doc.pages().get(page).ok_or(FlattenDocumentError::Read { page, source: ReadError::NoPage(page) })?;
            match cut_page(doc, page, opts, &color) {
                Ok(CutPage { list, notes, read, prepared: Prepared { flat, pictures, regions } }) => {
                    let blending = settings_of(page, &opts.settings, &opts.per_page).blending;
                    let mut raster =
                        Rasterizer::new(&list, color.settings.clone(), color.condition.clone(), &color.cms, opts.settings.cut.raster_dpi)
                            .with_blending(blending);
                    // The writer asks for the pictures in painting order, which is theirs.
                    let mut pictures = pictures.iter();
                    let mut picture = |region: &ComplexRegion| {
                        let Some(how) = pictures.next() else { return Ok(None) };
                        make_picture(&mut raster, &list, &color.cms, region, how)
                    };
                    let at = |source| FlattenDocumentError::Write { page, source };
                    let settings = page_settings(p, list.page).ok_or(at(WriteError::Page))?;
                    write_page(&mut writer, settings, &list, |surface| {
                        write_flattened_with_strokes(surface, (&list, &notes), &flat, &color.cms, opts.version, &mut fonts, &mut picture)
                    })
                    .map_err(at)?;
                    report.pages.push((page, FlattenPageReport { read, flatten: flat.report, raster: raster.report().clone() }));
                    report.regions.push((page, regions));
                }
                Err(FlattenDocumentError::Read { source: e, .. }) if opts.unreadable == Unreadable::Keep => {
                    let (w, h) = p.render_dimensions();
                    let bbox = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
                    let at = |source| FlattenDocumentError::Write { page, source };
                    let settings = page_settings(p, bbox).ok_or(at(WriteError::Page))?;
                    let size = Size::from_wh(w, h).ok_or(at(WriteError::Page))?;
                    let source = source.get_or_insert_with(|| PdfDocument::new(doc.clone()));
                    let mut page_builder = writer.document_mut().start_page_with(settings);
                    let mut surface = page_builder.surface();
                    surface.draw_pdf_page(source, size, page);
                    surface.finish();
                    page_builder.finish();
                    report.unflattened.push((page, e.to_string()));
                }
                Err(e) => return Err(e),
            }
            progress(done + 1, total);
        }
        current.set(None);
        Ok(writer.finish()?)
    });
    let bytes = written.map_err(|e| match (e, current.get()) {
        (FlattenDocumentError::Serialize(source), Some(page)) => FlattenDocumentError::Write { page, source: WriteError::Pdf(source) },
        (e, _) => e,
    })?;
    report.totals = totals(&report.pages);
    Ok((bytes, report))
}

impl FlattenDocumentReport {
    /// Notes that `page` prints for another condition than the one written.
    fn intent(&mut self, page: usize, color: &Rc<PageColor>, first: &Rc<PageColor>) {
        if !Rc::ptr_eq(color, first) && !same_condition(&color.condition, &first.condition) {
            self.other_intents.push(page);
        }
    }
}

/// Draws one page of `list.page`'s size with `draw`, in page space.
fn write_page(
    writer: &mut Writer,
    settings: PageSettings,
    list: &DisplayList,
    draw: impl FnOnce(&mut craft_pdf::write::backend::surface::Surface<'_>) -> Result<(), WriteError>,
) -> Result<(), WriteError> {
    let box_ = list.page;
    let mut page_builder = writer.document_mut().start_page_with(settings);
    let mut surface = page_builder.surface();
    let shifted = box_.x0 != 0.0 || box_.y0 != 0.0;
    if shifted {
        surface.push_transform(&Transform::from_translate(-box_.x0 as f32, -box_.y0 as f32));
    }
    let drawn = draw(&mut surface);
    if shifted {
        surface.pop();
    }
    surface.finish();
    page_builder.finish();
    drawn
}

/// A page of `bbox`'s size (page space) with the source page's TrimBox, BleedBox and ArtBox,
/// mapped into page space and clipped to `bbox`.
fn page_settings(p: &Page<'_>, bbox: Rect) -> Option<PageSettings> {
    let size = PageSettings::from_wh(bbox.width() as f32, bbox.height() as f32).filter(|_| bbox.is_finite())?;
    let to_page = p.initial_transform(true).to_kurbo();
    let mapped = |key: &[u8]| {
        let r = p.raw().get::<PdfRect>(key)?;
        let r = to_page.transform_rect_bbox(Rect::new(r.x0, r.y0, r.x1, r.y1)).intersect(bbox);
        if !(r.is_finite() && r.width() > 0.0 && r.height() > 0.0) {
            return None;
        }
        KRect::from_ltrb((r.x0 - bbox.x0) as f32, (r.y0 - bbox.y0) as f32, (r.x1 - bbox.x0) as f32, (r.y1 - bbox.y0) as f32)
    };
    Some(size.with_trim_box(mapped(TRIM_BOX)).with_bleed_box(mapped(BLEED_BOX)).with_art_box(mapped(ART_BOX)))
}

/// The source's title, author, creation and modification dates, and `producer`.
fn metadata(doc: &Pdf, producer: &str) -> Metadata {
    let info = doc.metadata();
    let text = |bytes: &Option<Vec<u8>>| bytes.as_deref().map(|b| pdf_text(b).trim().to_string()).filter(|s| !s.is_empty());
    Metadata {
        producer: producer.to_string(),
        title: text(&info.title),
        authors: text(&info.author).into_iter().collect(),
        created: info.creation_date.as_ref().map(date),
        modified: info.modification_date.as_ref().map(date),
        ..Metadata::default()
    }
}

fn date(d: &PdfDate) -> DateTime {
    DateTime::new(d.year)
        .month(d.month)
        .day(d.day)
        .hour(d.hour)
        .minute(d.minute)
        .second(d.second)
        .utc_offset_hour(d.utc_offset_hour)
        .utc_offset_minute(d.utc_offset_minute)
}

fn totals(pages: &[(usize, FlattenPageReport)]) -> FlattenTotals {
    let mut t = FlattenTotals::default();
    for (_, r) in pages {
        t.flattened += r.flatten.flattened;
        t.complex_regions += r.flatten.complex_regions;
        t.complex_groups += r.flatten.complex_groups.len();
        t.raster_images += r.raster.images;
        t.raster_pixels += r.raster.pixels;
        t.lowest_dpi = match (t.lowest_dpi, r.raster.lowest_dpi) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        t.images += r.read.images;
        t.unreadable_images += r.read.unreadable_images;
        t.dropped_tilings += r.read.dropped_tilings;
        t.dropped_inks += r.read.dropped_inks;
        t.dropped_annotations += r.read.dropped_annotations;
    }
    t
}

/// A page's printing condition, for reading, separating and writing.
struct PageColor {
    /// With the output intent.
    settings: SerializeSettings,
    cms: CmsConversion,
    condition: Fallback,
    read: ReadColor,
}

/// The [`PageColor`]s of a document: one for the pages without their own output intents, one per
/// page with them.
struct Colors<'d> {
    doc: &'d Pdf,
    fallback: &'d Fallback,
    cache: HashMap<Option<usize>, Rc<PageColor>>,
}

impl Colors<'_> {
    fn get(&mut self, page: usize) -> Result<Rc<PageColor>, FlattenDocumentError> {
        let own =
            self.doc.pages().get(page).and_then(|p| p.raw().get::<Array<'_>>(OUTPUT_INTENTS)).is_some_and(|a| a.iter::<Dict<'_>>().next().is_some());
        let key = own.then_some(page);
        if let Some(color) = self.cache.get(&key) {
            return Ok(color.clone());
        }
        let read = read_color(self.doc, page, self.fallback).map_err(|source| FlattenDocumentError::Read { page, source })?;
        let (settings, cms, condition) = printing(self.doc, page, self.fallback).map_err(|source| FlattenDocumentError::Write { page, source })?;
        let color = Rc::new(PageColor { settings, cms, condition, read });
        self.cache.insert(key, color.clone());
        Ok(color)
    }
}

fn same_condition(a: &Fallback, b: &Fallback) -> bool {
    match (a, b) {
        (Fallback::Profile(a), Fallback::Profile(b)) => a == b,
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// The output's serialize settings and printing condition for page `page`: its output intent
/// written again, else `fallback`'s profile, else FOGRA39.
fn printing(doc: &Pdf, page: usize, fallback: &Fallback) -> Result<(SerializeSettings, CmsConversion, Fallback), WriteError> {
    let fogra39 = || -> Result<_, WriteError> {
        // Reading the profile is the slow part of writing a small page; it is the usual one.
        static SETTINGS: OnceLock<Option<SerializeSettings>> = OnceLock::new();
        let settings = SETTINGS.get_or_init(|| print_settings::settings(PrintColor::fogra39(craft_cms::builtin::COATED_FOGRA39_ICC)).ok());
        let settings = settings.clone().ok_or(WriteError::Pdf(pdf_write::WriteError::InvalidProfile))?;
        Ok((settings, CmsConversion::fogra39(), Fallback::Fogra39))
    };
    let custom = |icc: &[u8], color: PrintColor<'_>| {
        if icc == craft_cms::builtin::COATED_FOGRA39_ICC {
            return fogra39().ok();
        }
        let cms = CmsConversion::new(icc).ok()?;
        let settings = print_settings::settings(color).ok()?;
        Some((settings, cms, Fallback::Profile(icc.into())))
    };
    let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| plates::output_intent_profile(doc, page))).ok().flatten();
    if let Some(intent) = found {
        let color = PrintColor {
            profile: &intent.icc,
            condition_identifier: intent.identifier.as_deref().unwrap_or("Custom"),
            condition: intent.condition.as_deref(),
            registry_name: intent.registry_name.as_deref(),
            info: intent.info.as_deref().or(intent.condition.as_deref()),
        };
        if let Some(found) = custom(&intent.icc, color) {
            return Ok(found);
        }
    }
    if let Fallback::Profile(icc) = fallback {
        let color = PrintColor {
            profile: icc,
            condition_identifier: "Custom",
            condition: None,
            registry_name: None,
            info: Some("Custom CMYK printing condition"),
        };
        if let Some(found) = custom(icc, color) {
            return Ok(found);
        }
    }
    fogra39()
}
