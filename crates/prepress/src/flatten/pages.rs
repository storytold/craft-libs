//! [`flatten_pages`] and [`analyze_pages`]: chosen pages of a PDF, each with its own
//! [`FlattenSettings`].

use std::collections::BTreeMap;

use craft_pdf::write::backend::configure::PdfVersion;

use super::document::{self, FlattenDocumentError, FlattenDocumentReport, Unreadable};
use super::pdf::ReadOptions;
use super::policy::FlattenSettings;
use super::{FlattenDocumentOptions, FlattenSweepLimits};

/// Which pages [`flatten_pages`] flattens, and how it reads and writes them.
#[derive(Clone, Debug, Default)]
pub struct FlattenPagesOptions {
    /// How the PDF interpreter reads each page.
    pub read: ReadOptions,
    /// How a page without its own settings is flattened.
    pub settings: FlattenSettings,
    /// Settings of single pages, by page of the source from 0. Pages that aren't flattened are
    /// ignored.
    pub per_page: BTreeMap<usize, FlattenSettings>,
    /// The pages of the source to flatten, from 0; all when `None`. The output holds these pages
    /// in this order; a page listed twice is flattened and written twice.
    pub pages: Option<Vec<usize>>,
    /// Written as `/Producer`.
    pub producer: String,
    /// What to do with a page the interpreter cannot read.
    pub unreadable: Unreadable,
    /// The output's PDF version; see [`FlattenDocumentOptions::version`].
    pub version: PdfVersion,
    /// See [`FlattenDocumentOptions::pdfx_version`].
    pub pdfx_version: Option<String>,
    /// See [`FlattenDocumentOptions::pdfx_conformance`].
    pub pdfx_conformance: Option<String>,
    /// Limits of the region sweeps.
    pub limits: FlattenSweepLimits,
}

impl FlattenPagesOptions {
    /// What [`flatten_document`](super::flatten_document) does with `opts`, for every page.
    pub(super) fn of_document(opts: &FlattenDocumentOptions, limits: &FlattenSweepLimits) -> Self {
        Self {
            read: opts.read.clone(),
            settings: FlattenSettings { cut: opts.flatten, ..FlattenSettings::default() },
            per_page: BTreeMap::new(),
            pages: None,
            producer: opts.producer.clone(),
            unreadable: opts.unreadable,
            version: opts.version,
            pdfx_version: opts.pdfx_version.clone(),
            pdfx_conformance: opts.pdfx_conformance.clone(),
            limits: *limits,
        }
    }
}

/// The pages of `pdf` that `opts` chooses with their transparency flattened, as one PDF, calling
/// `progress(done, total)` after each page. What carries over is what
/// [`flatten_document`](super::flatten_document) carries over. An empty page list, or a page the
/// document doesn't have, is a [`FlattenDocumentError::PageRange`].
pub fn flatten_pages(
    pdf: &[u8],
    opts: &FlattenPagesOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<(Vec<u8>, FlattenDocumentReport), FlattenDocumentError> {
    document::flatten_listed(pdf, opts, progress)
}

/// What [`flatten_pages`] would report, without making pictures or a PDF: the
/// [`raster`](super::FlattenPageReport::raster) reports are empty. An error that only writing a
/// page finds isn't found.
pub fn analyze_pages(
    pdf: &[u8],
    opts: &FlattenPagesOptions,
    progress: &mut dyn FnMut(usize, usize),
) -> Result<FlattenDocumentReport, FlattenDocumentError> {
    document::analyze_listed(pdf, opts, progress)
}
