// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer): the `keyword` accessor of
// `FallbackReason` (crates/pdfcer-print/src/pdf_direct.rs), and the resolution record and wording.
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in this crate's NOTICE.
//! What a print job did to the resolution it was asked for: every picture drawn for it, at what
//! resolution and why lower, the sheets that kept their vectors, and how much of each limit the
//! job used. Platform-neutral data, filled by whatever draws pictures for the job (Print as
//! image, a document that allows only low-resolution printing, the spooler copy's flattening, a
//! browser print), so an app's dialog, its automation and its tests can say what happened.
//!
//! Each enum has a stable `keyword` for machine output; the wording a person
//! reads is the caller's.

/// Where a job went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Route {
    /// The print-ready PDF was written to a file.
    File,
    /// The system spooler took the print-ready PDF (Windows' print path or CUPS). It draws the
    /// vector content at the printer's own resolution, which the app is not told.
    Spooler,
    /// A browser printed a picture of each sheet.
    Browser,
}

impl Route {
    /// The stable name for machine output.
    pub fn keyword(self) -> &'static str {
        match self {
            Route::File => "file",
            Route::Spooler => "spooler",
            Route::Browser => "browser",
        }
    }
}

/// What drew a picture, and so what its index counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Step {
    /// Print as image, or a document that allows only low-resolution printing: one picture per
    /// document page used; the index is the page's (0-based).
    AsImage,
    /// A sheet that uses transparency made into an opaque picture for a GDI driver; the index is
    /// the sheet's (0-based).
    Flatten,
    /// A browser print: one picture per sheet; the index is the sheet's (0-based).
    Browser,
}

impl Step {
    /// The stable name for machine output.
    pub fn keyword(self) -> &'static str {
        match self {
            Step::AsImage => "as_image",
            Step::Flatten => "flatten",
            Step::Browser => "browser",
        }
    }
}

/// Why a picture is at less than the resolution asked for: the limit that set it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Lowered {
    /// The document allows only low-resolution printing (ISO 32000-2 Table 22, bit 12).
    Permission,
    /// The renderer's own limit on one picture's pixels or longer side.
    Renderer,
    /// The flattening limit on one sheet's pixels.
    SheetPixels,
    /// The flattening limit on one sheet's longer side.
    SheetSide,
    /// A browser print of many sheets draws each at less.
    SheetCount,
}

impl Lowered {
    /// The stable name for machine output.
    pub fn keyword(self) -> &'static str {
        match self {
            Lowered::Permission => "permission",
            Lowered::Renderer => "renderer_limit",
            Lowered::SheetPixels => "sheet_pixels",
            Lowered::SheetSide => "sheet_side",
            Lowered::SheetCount => "sheet_count",
        }
    }
}

/// One picture drawn for the job. Build it with [`Picture::new`].
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Picture {
    /// What drew it.
    pub step: Step,
    /// The page's or sheet's index (0-based), per [`Step`].
    pub index: usize,
    /// The resolution asked for, in dpi; `None` when the page would have printed as vectors
    /// (a document that allows only low-resolution printing turns it into a picture).
    pub asked: Option<f64>,
    /// The resolution drawn at, in dpi (one scale for both axes).
    pub used: f64,
    /// Why `used` is below `asked`; `None` when it isn't.
    pub lowered: Option<Lowered>,
    /// The picture's width in pixels.
    pub width: u32,
    /// The picture's height in pixels.
    pub height: u32,
}

impl Picture {
    /// A picture drawn by `step` for the page or sheet at `index`, `pixels` (width, height) in
    /// size, at `used` dpi. It starts with no resolution asked and not lowered; say otherwise with
    /// [`with_asked`](Self::with_asked) and [`with_lowered`](Self::with_lowered).
    pub fn new(step: Step, index: usize, pixels: (u32, u32), used: f64) -> Self {
        Picture { step, index, asked: None, used, lowered: None, width: pixels.0, height: pixels.1 }
    }

    /// Set the resolution asked for, in dpi; `None` when the page would have printed as vectors.
    #[must_use]
    pub fn with_asked(mut self, asked: Option<f64>) -> Self {
        self.asked = asked;
        self
    }

    /// Set why the picture is below the resolution asked for; `None` when it isn't.
    #[must_use]
    pub fn with_lowered(mut self, lowered: Option<Lowered>) -> Self {
        self.lowered = lowered;
        self
    }
}

/// Why a sheet that uses transparency kept its vectors instead of being flattened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unflattened {
    /// Its picture would have taken the job's flattened pictures past their byte limit.
    Budget,
    /// Its picture could not be drawn or placed on the sheet.
    NotDrawn,
    /// The copy could not be rendered or written, or the flattening failed, so no sheet was flattened.
    CopyFailed,
}

impl Unflattened {
    /// The stable name for machine output.
    pub fn keyword(self) -> &'static str {
        match self {
            Unflattened::Budget => "budget",
            Unflattened::NotDrawn => "not_drawn",
            Unflattened::CopyFailed => "copy_failed",
        }
    }
}

/// A sheet left as vectors; `sheet` is `None` when the reason covers every sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeptVectors {
    /// The sheet's index (0-based), or `None` for all of them.
    pub sheet: Option<usize>,
    /// Why it kept them.
    pub reason: Unflattened,
}

impl KeptVectors {
    /// The sheet at `index` (0-based) kept its vectors for `reason`.
    pub fn sheet(index: usize, reason: Unflattened) -> Self {
        KeptVectors { sheet: Some(index), reason }
    }

    /// Every sheet kept its vectors for `reason`.
    pub fn all(reason: Unflattened) -> Self {
        KeptVectors { sheet: None, reason }
    }
}

/// A limit the job is held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LimitKind {
    /// Encoded bytes of all flattened pictures in one job.
    FlattenedBytes,
    /// Pixels of the largest flattened sheet.
    FlattenedSheetPixels,
    /// Pixels along the longest flattened sheet side.
    FlattenedSheetSide,
    /// Pixels of the largest picture the renderer drew.
    RendererPixels,
    /// Pixels along the longest side the renderer drew.
    RendererSide,
    /// Encoded bytes of all pictures a browser print holds.
    BrowserBytes,
    /// Sheets in one browser print.
    BrowserSheets,
}

impl LimitKind {
    /// The stable name for machine output.
    pub fn keyword(self) -> &'static str {
        match self {
            LimitKind::FlattenedBytes => "flattened_bytes",
            LimitKind::FlattenedSheetPixels => "flattened_sheet_pixels",
            LimitKind::FlattenedSheetSide => "flattened_sheet_side",
            LimitKind::RendererPixels => "renderer_pixels",
            LimitKind::RendererSide => "renderer_side",
            LimitKind::BrowserBytes => "browser_bytes",
            LimitKind::BrowserSheets => "browser_sheets",
        }
    }

    /// Whether the limit is on the job's total (its uses add up) rather than on each picture.
    pub fn is_total(self) -> bool {
        matches!(self, LimitKind::FlattenedBytes | LimitKind::BrowserBytes | LimitKind::BrowserSheets)
    }
}

/// How much of a limit the job used: the total for a running budget, the largest for a
/// per-picture one. Made by [`PrintReport::charge`]; read it from [`PrintReport::limits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LimitUse {
    /// The limit.
    pub kind: LimitKind,
    /// What the job used of it, in the limit's unit.
    pub used: u64,
    /// The most the job is held to, in the same unit.
    pub limit: u64,
}

/// What a print job did to its resolution.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct PrintReport {
    /// Where the job went; `None` until it has gone somewhere.
    pub route: Option<Route>,
    /// Every picture drawn for the job, in the order drawn.
    pub pictures: Vec<Picture>,
    /// The sheets left as vectors.
    pub kept_vectors: Vec<KeptVectors>,
    /// How much of each limit the job used.
    pub limits: Vec<LimitUse>,
}

impl PrintReport {
    /// An empty report for a job that went to `route`. [`Default`] is the one with no route yet.
    pub fn on(route: Route) -> Self {
        PrintReport { route: Some(route), ..Default::default() }
    }

    /// The pictures drawn at less than asked.
    pub fn lowered(&self) -> impl Iterator<Item = &Picture> {
        self.pictures.iter().filter(|p| p.lowered.is_some())
    }

    /// Whether anything printed at less than asked, or kept vectors it was to lose: what a
    /// person should be told.
    pub fn worth_telling(&self) -> bool {
        self.lowered().next().is_some() || !self.kept_vectors.is_empty()
    }

    /// The lowest resolution a lowered picture was drawn at.
    pub fn lowest_lowered(&self) -> Option<f64> {
        self.lowered().map(|p| p.used).reduce(f64::min)
    }

    /// Record `used` of a limit: added up for a limit on the job's total, else kept as the
    /// largest.
    pub fn charge(&mut self, kind: LimitKind, used: u64, limit: u64) {
        match self.limits.iter_mut().find(|l| l.kind == kind) {
            Some(l) if kind.is_total() => l.used = l.used.saturating_add(used),
            Some(l) => l.used = l.used.max(used),
            None => self.limits.push(LimitUse { kind, used, limit }),
        }
    }

    /// `other`'s pictures, vectors kept and limits added to these.
    pub fn absorb(&mut self, other: PrintReport) {
        if other.route.is_some() {
            self.route = other.route;
        }
        self.pictures.extend(other.pictures);
        self.kept_vectors.extend(other.kept_vectors);
        for l in other.limits {
            self.charge(l.kind, l.used, l.limit);
        }
    }
}

/// The limit that lowered a picture asked for at `asked` dpi to `used` dpi: `None` when it was
/// drawn as asked (within half a dpi). `capped` is the resolution after `cap` applied and before
/// `limit` did. A `used` below `capped` was lowered further by `limit` (the picture's own limit,
/// such as the renderer's), so the result is `Some(limit)`; otherwise `cap` (an outer limit, such
/// as the document's permission) set it, and the result is `Some(cap)`.
pub fn lowered_by(asked: f64, used: f64, capped: f64, limit: Lowered, cap: Lowered) -> Option<Lowered> {
    if used >= asked - 0.5 {
        None
    } else if used < capped - 0.5 {
        Some(limit)
    } else {
        Some(cap)
    }
}

/// `used`, or `target` when `used` is within half a dpi of it (an `f32` scale's round-off).
pub fn snapped(used: f64, target: f64) -> f64 {
    if (used - target).abs() <= 0.5 { target } else { used }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    fn picture(lowered: Option<Lowered>, used: f64) -> Picture {
        Picture::new(Step::AsImage, 0, (1, 1), used).with_asked(Some(300.0)).with_lowered(lowered)
    }

    #[trial]
    fn a_report_is_worth_telling_only_when_something_was_lowered_or_kept() {
        let mut r = PrintReport { pictures: vec![picture(None, 300.0)], ..Default::default() };
        assert!(!r.worth_telling());
        r.pictures.push(picture(Some(Lowered::Renderer), 212.0));
        r.pictures.push(picture(Some(Lowered::Permission), 150.0));
        assert!(r.worth_telling());
        assert_eq!(r.lowest_lowered(), Some(150.0));
        let kept = PrintReport { kept_vectors: vec![KeptVectors { sheet: Some(3), reason: Unflattened::Budget }], ..Default::default() };
        assert!(kept.worth_telling());
    }

    #[trial]
    fn a_running_limit_adds_up_and_a_per_picture_one_keeps_the_largest() {
        let mut r = PrintReport::default();
        r.charge(LimitKind::FlattenedBytes, 10, 100);
        r.charge(LimitKind::FlattenedBytes, 15, 100);
        r.charge(LimitKind::RendererPixels, 7, 64);
        r.charge(LimitKind::RendererPixels, 5, 64);
        let mut merged = PrintReport::default();
        merged.charge(LimitKind::FlattenedBytes, 5, 100);
        merged.absorb(r.clone());
        assert_eq!(
            merged.limits,
            [LimitUse { kind: LimitKind::FlattenedBytes, used: 30, limit: 100 }, LimitUse { kind: LimitKind::RendererPixels, used: 7, limit: 64 }]
        );
    }

    #[trial]
    fn constructors_fill_the_fields_they_name() {
        let p = Picture::new(Step::Flatten, 2, (30, 40), 150.0).with_asked(Some(300.0)).with_lowered(Some(Lowered::SheetSide));
        assert_eq!((p.step, p.index, p.width, p.height), (Step::Flatten, 2, 30, 40));
        assert_eq!((p.asked, p.used, p.lowered), (Some(300.0), 150.0, Some(Lowered::SheetSide)));
        assert_eq!(Picture::new(Step::Browser, 0, (1, 1), 72.0).asked, None);
        assert_eq!(KeptVectors::sheet(1, Unflattened::Budget), KeptVectors { sheet: Some(1), reason: Unflattened::Budget });
        assert_eq!(KeptVectors::all(Unflattened::CopyFailed).sheet, None);
        assert_eq!(PrintReport::on(Route::Spooler).route, Some(Route::Spooler));
    }

    #[trial]
    fn the_limit_that_set_the_resolution_is_the_reason() {
        let (limit, cap) = (Lowered::Renderer, Lowered::Permission);
        assert_eq!(lowered_by(300.0, 300.0, 300.0, limit, cap), None);
        assert_eq!(lowered_by(300.0, 299.8, 300.0, limit, cap), None, "half a dpi is noise");
        assert_eq!(lowered_by(600.0, 150.0, 150.0, limit, cap), Some(cap));
        assert_eq!(lowered_by(600.0, 120.0, 150.0, limit, cap), Some(limit));
    }

    #[trial]
    fn half_a_dpi_is_noise_to_both_helpers() {
        let reason = |used| lowered_by(300.0, used, 300.0, Lowered::Renderer, Lowered::Permission);
        assert_eq!((snapped(299.5, 300.0), reason(299.5)), (300.0, None));
        assert_eq!((snapped(299.25, 300.0), reason(299.25)), (299.25, Some(Lowered::Renderer)));
    }
}
