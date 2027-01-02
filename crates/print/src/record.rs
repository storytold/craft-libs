// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! A recording print target: it keeps what the application submitted (the print-ready PDF and
//! the job settings) instead of sending it to a printer, so tests and bug reports can check a
//! job without one. A recording shows what the application asked for. It is not evidence of what
//! a driver, a spooler or a printer did with the job.
//!
//! [The recorder](crate::record::Recorder) is a [spool backend](crate::spool::SpoolBackend): give it to
//! [`Spool::with_backend`](crate::spool::Spool::with_backend) in place of the system's and the
//! application's own print path runs unchanged up to the point a job would reach the spooler.
//! It is the same on every platform, because it sits above the per-platform spoolers.

use std::sync::{Arc, Mutex, PoisonError};

use crate::spool::{Pending, SheetObserver, SpoolBackend};
use crate::submission::{Failure, JobId, Outcome, Receipt};
use crate::{Cancel, Duplex, Job, Scaling, WindowsRoute};

/// What every recording is, stated in its summary.
pub const SUBMITTED_ONLY: &str = "What the application submitted for printing: the prepared pages and the job settings. It does not show what the driver or the printer did with them.";

/// The one printer a [`Recorder`] lists. Any printer name a job gives is recorded the same way.
pub const RECORDING_PRINTER: &str = "Recording printer";

/// The most jobs one [`Recorder`] keeps.
const MAX_JOBS: usize = 256;
/// The most PDF bytes one [`Recorder`] keeps over all its jobs.
const MAX_BYTES: usize = 512 << 20;
/// The most sheets a recording lists; a larger job is recorded without its sheet plan.
const MAX_SHEETS: usize = 100_000;
/// Points per millimetre.
const POINTS_PER_MM: f64 = 72.0 / 25.4;

/// The job settings as submitted. The printer's queue name and the job title are not kept, so a
/// recording can be attached to a bug report without naming either.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct Settings {
    /// Whether a printer was chosen; `false` is the system default printer.
    pub printer_chosen: bool,
    /// Copies, clamped to 1..=999 as the spoolers clamp them.
    pub copies: u32,
    /// Whether copies come out as complete sets.
    pub collate: bool,
    /// One- or two-sided printing.
    pub sides: Sides,
    /// How sheets are fitted to the paper.
    pub scaling: Fit,
    /// Whether the job asks for monochrome.
    pub grayscale: bool,
    /// Whether the caller already made the pages grey.
    pub grey_pages: bool,
    /// The driver options by name. A value is kept only for the page-layout options in
    /// [`LAYOUT_OPTIONS`]; any other option's value may be private (a PIN, an account code) and is
    /// `None`. Names that are not plain option keywords are dropped, and at most
    /// [`MAX_OPTIONS`] are kept.
    pub options: Vec<JobOption>,
    /// Whether the job carries settings from the Windows driver's own dialog. Their bytes are not kept.
    pub driver_settings: bool,
    /// The Windows route asked for; other platforms ignore it.
    pub windows_route: Route,
}

/// One driver option of a recorded job.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct JobOption {
    /// The option's name, as given.
    pub name: String,
    /// Its value, for a page-layout option only.
    pub value: Option<String>,
}

/// The options whose values are recorded (compared without regard to case): sides, paper, scaling
/// and orientation, which say how the pages are laid out and nothing about who prints them.
pub const LAYOUT_OPTIONS: &[&str] =
    &["sides", "Duplex", "media", "PageSize", "PageRegion", "print-scaling", "fit-to-page", "orientation-requested", "number-up", "collate"];

/// The most driver options a recording keeps.
pub const MAX_OPTIONS: usize = 64;

/// A plain option keyword: what the CUPS backend passes on.
fn is_keyword(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b':' | b'=' | b'"'))
}

fn options_of(options: &[(String, String)]) -> Vec<JobOption> {
    options
        .iter()
        .filter(|(name, _)| is_keyword(name))
        .take(MAX_OPTIONS)
        .map(|(name, value)| JobOption {
            name: name.clone(),
            value: (LAYOUT_OPTIONS.iter().any(|known| known.eq_ignore_ascii_case(name)) && is_keyword(value)).then(|| value.clone()),
        })
        .collect()
}

/// One- or two-sided printing, as submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Sides {
    /// Left to the printer's own default.
    PrinterDefault,
    /// One side of each sheet.
    OneSided,
    /// Both sides, flipping on the long edge.
    LongEdge,
    /// Both sides, flipping on the short edge.
    ShortEdge,
}

/// How sheets are fitted to the paper, as submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Fit {
    /// The PDF's page size, unscaled.
    ActualSize,
    /// Oversized sheets shrunk to the paper.
    ShrinkToFit,
}

/// The Windows route, as submitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Route {
    /// Vectors through the XPS print API.
    Xps,
    /// Bitmaps on a GDI printer DC.
    GdiRaster,
}

impl Settings {
    fn of(job: &Job) -> Self {
        Self {
            printer_chosen: job.printer.as_deref().is_some_and(|p| !p.is_empty()),
            copies: job.copies.clamp(1, 999),
            collate: job.collate,
            sides: match job.duplex {
                None => Sides::PrinterDefault,
                Some(Duplex::Off) => Sides::OneSided,
                Some(Duplex::LongEdge) => Sides::LongEdge,
                Some(Duplex::ShortEdge) => Sides::ShortEdge,
            },
            scaling: match job.scaling {
                Scaling::Exact => Fit::ActualSize,
                Scaling::ShrinkToFit => Fit::ShrinkToFit,
            },
            grayscale: job.grayscale,
            grey_pages: job.grey_pages,
            options: options_of(&job.options),
            driver_settings: job.driver_settings.is_some(),
            windows_route: match job.windows_route {
                WindowsRoute::Xps => Route::Xps,
                WindowsRoute::GdiRaster => Route::GdiRaster,
            },
        }
    }
}

/// One page of the submitted PDF: its visible box with `/Rotate` applied.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct Page {
    /// Width in points.
    pub width_pt: f64,
    /// Height in points.
    pub height_pt: f64,
    /// Width in millimetres.
    pub width_mm: f64,
    /// Height in millimetres.
    pub height_mm: f64,
    /// `/Rotate`: 0, 90, 180 or 270.
    pub rotate: u32,
}

/// The pages of the submitted PDF.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Pages {
    /// Every page, in order.
    Read(Vec<Page>),
    /// The PDF could not be read for its pages; the reason.
    Unread(String),
}

/// What is on the back of a sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Back {
    /// A one-sided job: the back is not printed.
    OneSided,
    /// A two-sided job with nothing left for this back: it stays blank, so the next sheet starts
    /// on a front.
    Blank,
    /// The zero-based page printed on the back.
    Page(usize),
}

/// One sheet of the job, as the submitted settings lay the pages out. It is not a record of what
/// the printer produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct Sheet {
    /// The copy this sheet belongs to, from 1.
    pub copy: u32,
    /// The zero-based page printed on the front.
    pub front: usize,
    /// What is on the back.
    pub back: Back,
}

/// How the pages fall on sheets.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SheetPlan {
    /// Every sheet, in output order.
    Planned(Vec<Sheet>),
    /// The plan can't be told from the submission; the reason.
    Unknown(String),
}

/// One recorded job. Its `Debug` leaves out the PDF, so a failed assertion or a log line does not
/// print document content.
#[derive(Clone, PartialEq, serde::Serialize)]
#[non_exhaustive]
pub struct Recording {
    /// What a recording is: [`SUBMITTED_ONLY`].
    pub what: &'static str,
    /// The job settings.
    pub settings: Settings,
    /// The pages of the submitted PDF.
    pub pages: Pages,
    /// How the pages fall on sheets under these settings.
    pub sheets: SheetPlan,
    /// The submitted PDF, byte for byte.
    #[serde(skip)]
    pub pdf: Vec<u8>,
}

impl std::fmt::Debug for Recording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recording")
            .field("what", &self.what)
            .field("settings", &self.settings)
            .field("pages", &self.pages)
            .field("sheets", &self.sheets)
            .field("pdf_bytes", &self.pdf.len())
            .finish()
    }
}

impl Recording {
    /// Records `pdf` and `job` as submitted. `None` when the PDF's bytes can't be reserved.
    pub fn of(pdf: &[u8], job: &Job) -> Option<Self> {
        #[cfg(test)] // Test instrumentation: counts the PDFs copied and read.
        tests::READS.with(|reads| reads.set(reads.get() + 1));
        let mut kept = Vec::new();
        kept.try_reserve_exact(pdf.len()).ok()?;
        kept.extend_from_slice(pdf);
        let settings = Settings::of(job);
        let pages = pages_of(pdf);
        let sheets = match &pages {
            Pages::Read(pages) => match unplanned_layout(&job.options).or_else(|| sides_conflict(job)) {
                Some(why) => SheetPlan::Unknown(why),
                None => plan(pages.len(), settings.sides, settings.copies, settings.collate),
            },
            Pages::Unread(_) => SheetPlan::Unknown("the PDF's pages could not be read".into()),
        };
        Some(Self { what: SUBMITTED_ONLY, settings, pages, sheets, pdf: kept })
    }

    /// The recording without the PDF, as JSON.
    pub fn summary_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

fn pages_of(pdf: &[u8]) -> Pages {
    match crate::sheets::read(pdf) {
        Ok(read) => Pages::Read(
            read.sheets
                .iter()
                .map(|sheet| {
                    let (width_pt, height_pt) = sheet.size();
                    Page { width_pt, height_pt, width_mm: width_pt / POINTS_PER_MM, height_mm: height_pt / POINTS_PER_MM, rotate: sheet.rotate }
                })
                .collect(),
        ),
        Err(error) => Pages::Unread(error.to_string()),
    }
}

/// Why the job's options make the sheet plan unknowable: several pages on a side, booklet
/// imposition, banner sheets, or only some of the pages printed. `None` for a job that prints each
/// page on its own side. The list covers the common CUPS options, not every driver's; options a
/// Windows driver ticket carries never reach the recorder.
fn unplanned_layout(options: &[(String, String)]) -> Option<String> {
    options.iter().find_map(|(name, value)| {
        let value = value.trim();
        let is = |known: &str| name.eq_ignore_ascii_case(known);
        let unmodelled = if is("number-up") {
            value.parse::<u32>() != Ok(1)
        } else if is("booklet") || is("shiftedBooklet") {
            !value.eq_ignore_ascii_case("off") && !value.eq_ignore_ascii_case("false")
        } else if is("job-sheets") {
            !value.split(',').all(|sheet| sheet.trim().eq_ignore_ascii_case("none"))
        } else {
            is("page-ranges") || (is("page-set") && !value.eq_ignore_ascii_case("all"))
        };
        unmodelled.then(|| format!("the {name} option changes which pages print or how many go on a sheet, which the sheet plan does not model"))
    })
}

/// Why a `sides` option leaves the sheet plan unknowable: it names other sides than the job's
/// duplex setting. lp sends the options after the duplex setting and CUPS keeps the last
/// occurrence, so the driver, not `job.duplex`, decides. `None` when every `sides` option agrees,
/// spelled exactly as lp spells the duplex setting (CUPS keyword values are case-sensitive). An
/// option lp drops as malformed still counts: an unknown plan is never wrong.
fn sides_conflict(job: &Job) -> Option<String> {
    let duplex = match job.duplex? {
        Duplex::Off => "one-sided",
        Duplex::LongEdge => "two-sided-long-edge",
        Duplex::ShortEdge => "two-sided-short-edge",
    };
    job.options
        .iter()
        .any(|(name, value)| name.trim().eq_ignore_ascii_case("sides") && value != duplex)
        .then(|| "a sides option disagrees with the job's duplex setting, so the sheet plan does not know which applies".to_string())
}

/// The sheets of `pages` pages under the job's sides, copies and collation. A collated copy is a
/// whole set of sheets and an uncollated job repeats each sheet, with its back, before the next.
/// In a two-sided job an odd page count leaves the last back of each set blank, so no copy starts
/// on the back of the one before.
pub(crate) fn plan(pages: usize, sides: Sides, copies: u32, collate: bool) -> SheetPlan {
    let two_sided = match sides {
        Sides::PrinterDefault => return SheetPlan::Unknown("one- or two-sided printing is left to the printer's default".into()),
        Sides::OneSided => false,
        Sides::LongEdge | Sides::ShortEdge => true,
    };
    let per_set = if two_sided { pages.div_ceil(2) } else { pages };
    let copies = copies.clamp(1, 999);
    let Some(total) = per_set.checked_mul(copies as usize).filter(|&n| n <= MAX_SHEETS) else {
        return SheetPlan::Unknown(format!("the job has more than {MAX_SHEETS} sheets"));
    };
    let mut sheets = Vec::new();
    if sheets.try_reserve_exact(total).is_err() {
        return SheetPlan::Unknown("the sheet plan could not be allocated".into());
    }
    let sheet = |copy: u32, index: usize| {
        if !two_sided {
            return Sheet { copy, front: index, back: Back::OneSided };
        }
        let front = index.saturating_mul(2);
        let back = front.checked_add(1).filter(|&b| b < pages).map_or(Back::Blank, Back::Page);
        Sheet { copy, front, back }
    };
    if collate {
        for copy in 1..=copies {
            sheets.extend((0..per_set).map(|index| sheet(copy, index)));
        }
    } else {
        for index in 0..per_set {
            sheets.extend((1..=copies).map(|copy| sheet(copy, index)));
        }
    }
    SheetPlan::Planned(sheets)
}

/// A print target that records each job instead of printing it. Clones share the recordings, and
/// a recording is shared, not copied, by every read of it.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    kept: Arc<Mutex<Kept>>,
}

#[derive(Debug)]
struct Kept {
    jobs: Vec<Arc<Recording>>,
    bytes: usize,
    max_jobs: usize,
    max_bytes: usize,
}

impl Kept {
    /// The bytes held once a `len`-byte job is added, or why it can't be.
    fn room_for(&self, len: usize) -> Result<usize, Failure> {
        match self.bytes.checked_add(len).filter(|&b| b <= self.max_bytes) {
            Some(bytes) if self.jobs.len() < self.max_jobs => Ok(bytes),
            _ => Err(Failure::not_submitted(format!(
                "the recorder is full ({} jobs or {} MiB); nothing was recorded",
                self.max_jobs,
                self.max_bytes >> 20
            ))),
        }
    }
}

impl Default for Kept {
    fn default() -> Self {
        Self { jobs: Vec::new(), bytes: 0, max_jobs: MAX_JOBS, max_bytes: MAX_BYTES }
    }
}

impl Recorder {
    /// A recorder with nothing recorded.
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    fn with_limits(max_jobs: usize, max_bytes: usize) -> Self {
        Self { kept: Arc::new(Mutex::new(Kept { max_jobs, max_bytes, ..Kept::default() })) }
    }

    /// The jobs recorded so far, oldest first. Each is shared with the recorder, not copied.
    pub fn recordings(&self) -> Vec<Arc<Recording>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).jobs.clone()
    }

    /// The recording a [`submit`](Self::submit) receipt from this recorder names in its `job_id`;
    /// `None` for another backend's id. An id means something only to the recorder that issued
    /// it: it is the job's place in the list, which holds because jobs are never removed.
    pub fn recording(&self, id: &JobId) -> Option<Arc<Recording>> {
        let JobId::Recorded(n) = id else { return None };
        let index = usize::try_from(*n).ok()?.checked_sub(1)?;
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).jobs.get(index).cloned()
    }

    /// Whether another job can be recorded: false once the recorder holds its most jobs or its
    /// most bytes. A caller can check this before work it shouldn't do for a job that would be
    /// refused; a job can still be refused for its own size.
    pub fn has_room(&self) -> bool {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.jobs.len() < kept.max_jobs && kept.bytes < kept.max_bytes
    }

    /// Records `pdf` and `job` unless `cancel` stopped the job, as a spooler would take it. The
    /// receipt says nothing was printed; its `job_id` is [`JobId::Recorded`], for
    /// [`recording`](Self::recording).
    ///
    /// A job the recorder has no room for is refused before its PDF is copied or read. The room is
    /// checked again when the job is kept, so jobs submitted together can't overfill it.
    pub fn submit(&self, pdf: &[u8], job: &Job, cancel: &Cancel) -> Outcome {
        cancel.start_sending().map_err(|error| Failure::not_submitted(error.to_string()))?;
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).room_for(pdf.len())?;
        // Read the PDF without the lock, so one large job does not hold up the others.
        let recording = Recording::of(pdf, job).ok_or_else(|| Failure::not_submitted("the job could not be recorded: out of memory"))?;
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.bytes = kept.room_for(pdf.len())?;
        kept.jobs.push(Arc::new(recording));
        let n = kept.jobs.len();
        let mut receipt = Receipt::message(format!("recorded job {n}; nothing was sent to a printer"));
        receipt.job_id = u32::try_from(n).ok().map(JobId::Recorded);
        Ok(receipt)
    }

    /// Writes each recording to `dir`: `job-<n>.pdf` with the submitted PDF, and `recording.json`
    /// listing every job's summary with the name of its PDF. Returns the files written. The PDFs
    /// hold the document's content; `recording.json` does not.
    ///
    /// Nothing is replaced and no link is written through: each file is created new, and a name
    /// already taken by a file or a link moves on to `job-<n> (2).pdf` and so on, with
    /// `recording.json` naming each PDF as written. Browser wasm has no file system, so there it
    /// returns an I/O error and writes nothing. An error part way leaves the files already written
    /// in place; a file left part-written is removed.
    pub fn save(&self, dir: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
        let jobs = self.recordings();
        let mut written = Vec::new();
        let mut listed = Vec::new();
        for (n, job) in jobs.iter().enumerate() {
            let path = write_new(dir, &format!("job-{}", n.saturating_add(1)), "pdf", &job.pdf)?;
            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            listed.push(serde_json::json!({ "pdf": name, "job": &**job }));
            written.push(path);
        }
        let summary = serde_json::json!({ "what": SUBMITTED_ONLY, "jobs": listed });
        let text = serde_json::to_string_pretty(&summary).map_err(std::io::Error::other)?;
        written.push(write_new(dir, "recording", "json", text.as_bytes())?);
        Ok(written)
    }
}

/// The most names [`write_new`] tries for one file.
const MAX_NAMES: u32 = 1000;

/// Creates `<stem>.<ext>` in `dir`, else `<stem> (2).<ext>` and on, never opening an existing file
/// or link, and writes `bytes` to it. A file left part-written by a failed write is removed.
fn write_new(dir: &std::path::Path, stem: &str, ext: &str, bytes: &[u8]) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write as _;
    for n in 1..=MAX_NAMES {
        let path = if n == 1 { dir.join(format!("{stem}.{ext}")) } else { dir.join(format!("{stem} ({n}).{ext}")) };
        let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        return Ok(path);
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, format!("all {MAX_NAMES} names for {stem}.{ext} are taken")))
}

impl SpoolBackend for Recorder {
    /// One printer, [`RECORDING_PRINTER`], the default, so a print dialog over the recorder has a
    /// destination that reaches [`Recorder::submit`]. It always reports two-sided support, since
    /// any sides are recorded as asked.
    fn printers(&self) -> Option<Vec<crate::Printer>> {
        Some(vec![crate::Printer { name: RECORDING_PRINTER.into(), description: String::new(), default: true, two_sided: Some(true) }])
    }

    fn prepare(&self, pdf: Vec<u8>, job: Job) -> Pending {
        let Pending { cancel, run, waits_after_cancel } = self.prepare_with_receipt(pdf, job);
        Pending {
            cancel,
            run: Box::new(move || run().map(|receipt| receipt.message).map_err(|error| crate::Error::Spool(error.to_string()))),
            waits_after_cancel,
        }
    }

    fn prepare_with_receipt(&self, pdf: Vec<u8>, job: Job) -> Pending<Outcome> {
        self.prepare_observed(pdf, job, None)
    }

    fn prepare_observed(&self, pdf: Vec<u8>, job: Job, _progress: Option<SheetObserver>) -> Pending<Outcome> {
        let cancel = Cancel::new();
        let token = cancel.clone();
        let recorder = self.clone();
        Pending { cancel: Box::new(move || cancel.cancel()), run: Box::new(move || recorder.submit(&pdf, &job, &token)), waits_after_cancel: false }
    }
}

#[cfg(test)]
pub(crate) mod tests;
