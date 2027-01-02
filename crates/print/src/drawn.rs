// Portions adapted from pdfcer (https://github.com/KenM76/pdfcer).
// Copyright (c) 2026 Ken Mantle (KenM76). MIT License; the permission notice is in LICENSE-MIT.
//! Printing sheets the application draws itself, through GDI on Windows. The other Windows routes
//! hand the PDF to the system's own renderer and send XPS or bitmaps; here a [`SheetPainter`]
//! draws each sheet into the page, as a metafile of vector calls or as pixels at the printer's
//! resolution. A printer whose driver follows vector paths, such as an engraver or a cutter, gets
//! them that way.
//!
//! The job is sent with the driver's own settings (a DEVMODE), not a PrintTicket. The driver completes
//! them before anything is sent, and the job is refused when it does not keep the paper, the
//! two-sided choice or the color the job asks for, or scales it. Sheets are turned and shrunk onto
//! the paper as on the other routes. The application draws the copies, so the driver is asked for
//! one. A choice a driver keeps in its private settings, such as a booklet or several pages on a
//! sheet, stays as the user set it in the driver's dialog. It would join the copies, so for more
//! than one copy the driver converts the settings to a PrintTicket, and the job is refused when
//! the ticket has such a choice or cannot be read. A choice the ticket does not name in the Print
//! Schema's own terms is not seen.

#[cfg(any(test, windows))]
use crate::sheets::{self, Fit, Repeat, SAME};
use crate::submission::{Failure, Outcome};
#[cfg(any(test, windows))]
use crate::windows_route::{GdiStage, gdi_failure, unnumbered_page};
use crate::{Cancel, Error, Job, rgb};
#[cfg(any(test, windows))]
use crate::{Duplex, OutputColor, Scaling, dev_mode, submission::JobId, submission::Receipt};

/// The most pages one drawn job sends, copies and blank backs included.
pub const MAX_DRAWN_PAGES: usize = 1_000_000;

/// How far the driver's paper can be from the sheet, in points: a driver reports its paper in whole
/// device pixels.
#[cfg(any(test, windows))]
const PAPER_TOLERANCE: f64 = 1.0;

/// One sheet to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnSheet {
    /// The sheet's page index in the PDF given to [`SheetPainter::open`].
    pub index: usize,
    /// The device page it goes on, from the paper's top-left. The paper is the size of the sheet's
    /// page in the PDF to within one point a side: draw the sheet at its size in the PDF, because
    /// stretching it onto `page.paper` changes its scale.
    pub page: rgb::Page,
}

/// Draws the sheets of a drawn job.
pub trait SheetPainter: Send {
    /// The print-ready PDF as it will print: every sheet already at the job's paper size and
    /// orientation. Called once, before anything is sent; an error here sends nothing.
    fn open(&mut self, pdf: &[u8]) -> Result<(), Error>;
    /// Draws one sheet into the started page of `document`, once for each copy. An error cancels
    /// the job.
    fn paint(&mut self, sheet: &DrawnSheet, document: &mut rgb::Document) -> Result<(), Error>;
}

/// Prints a print-ready PDF with every sheet drawn by `painter` through GDI, as one job. Progress
/// counts the pages sent, copies and blank backs included. `output_file` prints to that file
/// instead of the device, for drivers that write files. [`Job::windows_route`] and
/// [`Job::options`] other than the color request do not apply.
///
/// `cancel` can stop the job until Windows is asked to create it in the spooler, once the driver's
/// final settings are accepted. A failure after it is created is
/// [`Failure::OutcomeUnknown`] with the job's ID, also when Windows cancelled the job: the printer
/// can already have taken pages. Windows only; elsewhere the job is refused.
pub fn submit_drawn(
    pdf: &[u8],
    job: &Job,
    painter: &mut dyn SheetPainter,
    output_file: Option<&str>,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
) -> Outcome {
    draw(pdf, job, painter, output_file, progress, cancel).inspect_err(crate::log_job_error)
}

/// Prints with [`submit_drawn`] a job that another route refused, and returns `refused` when that
/// is not safe or not useful. The job is drawn only when `refused` is [`Failure::NotSubmitted`], so
/// it cannot print twice, `cancel` has not cancelled it, and the printer's driver does not render
/// XPS itself ([`crate::xps_driver`] is `Some(false)`). When the drawn job is refused too, the
/// error has both reasons.
///
/// `refused` has to be the error of the last submission of this job, with this `job` and `cancel`.
/// `cancel` can stop the job again, as in [`submit_drawn`]. Name the printer
/// in [`Job::printer`]: without one the job goes to the printer that is the default now, which can
/// be another than the one that refused it.
///
/// ```no_run
/// # fn print(pdf: &[u8], job: &craft_print::Job, painter: &mut dyn craft_print::SheetPainter) -> craft_print::submission::Outcome {
/// let cancel = craft_print::Cancel::new();
/// craft_print::submit_cancellable_with_receipt(pdf, job, &mut |_, _| {}, &cancel)
///     .or_else(|refused| craft_print::draw_refused(refused, pdf, job, painter, &mut |_, _| {}, &cancel))
/// # }
/// ```
pub fn draw_refused(
    refused: Failure,
    pdf: &[u8],
    job: &Job,
    painter: &mut dyn SheetPainter,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
) -> Outcome {
    // The driver asked about and the driver printed with are one printer's, also when the default
    // printer changes in between.
    let gdi_printer = || {
        let printer = job.printer.clone().or_else(|| rgb::default_printer().ok().flatten())?;
        (crate::xps_driver(&printer) == Some(false)).then_some(printer)
    };
    after_refusal(refused, cancel, gdi_printer, |printer| {
        let job = Job { printer: Some(printer), ..job.clone() };
        submit_drawn(pdf, &job, painter, None, progress, cancel)
    })
}

/// Draws the job on the printer `gdi_printer` names, if `refused` and `cancel` allow it.
fn after_refusal(refused: Failure, cancel: &Cancel, gdi_printer: impl FnOnce() -> Option<String>, draw: impl FnOnce(String) -> Outcome) -> Outcome {
    let Failure::NotSubmitted { message: first, status: first_status } = &refused else { return Err(refused) };
    cancel.reopen();
    if cancel.is_cancelled() {
        return Err(refused);
    }
    // Asking the driver can take long enough for the user to cancel.
    let Some(printer) = gdi_printer().filter(|_| !cancel.is_cancelled()) else { return Err(refused) };
    match draw(printer) {
        Err(Failure::NotSubmitted { message, status }) if message != *first => Err(Failure::NotSubmitted {
            message: format!("{first}. Drawing the job through GDI failed too: {message}"),
            status: status.or(*first_status),
        }),
        Err(Failure::NotSubmitted { .. }) => Err(refused),
        outcome => outcome,
    }
}

#[cfg(not(windows))]
fn draw(_: &[u8], _: &Job, _: &mut dyn SheetPainter, _: Option<&str>, _: &mut dyn FnMut(usize, usize), _: &Cancel) -> Outcome {
    Err(Failure::not_submitted("printing sheets drawn by the application needs Windows; use the standard route"))
}

#[cfg(windows)]
fn draw(
    pdf: &[u8],
    job: &Job,
    painter: &mut dyn SheetPainter,
    output_file: Option<&str>,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
) -> Outcome {
    cancel.check_cancelled()?;
    let printer = match &job.printer {
        Some(printer) => printer.clone(),
        None => rgb::default_printer().map_err(not_sent)?.ok_or_else(|| Failure::not_submitted("there is no default printer; choose a printer"))?,
    };
    crate::progress::run(progress, move |sender| {
        let start = |ready: &Ready, check: Check<'_>| {
            let start = rgb::DocumentJob {
                printer: &printer,
                settings: Some(&ready.settings),
                title: &job.title,
                output_file,
                color_policy: rgb::ColorPolicy::DriverManaged,
                manual_copies: true,
            };
            rgb::Document::start_checked(&start, check)
        };
        draw_on(
            &Queue(&printer),
            &printer,
            pdf,
            job,
            painter,
            cancel,
            start,
            &mut |sent, total| {
                let _ = sender.send((sent, total));
            },
            cfg!(feature = "pdf-rewrite"),
        )
    })
}

/// Looks at the settings a job is about to start with and their page, and can still refuse it.
#[cfg(any(test, windows))]
type Check<'a> = &'a dyn Fn(&rgb::DevMode, &rgb::Page) -> rgb::Result<()>;

/// Settles the job with `driver`, opens the painter, and sends the job that `start` creates. The
/// job can be cancelled until `start` has the driver's final settings accepted.
#[cfg(any(test, windows))]
#[expect(clippy::too_many_arguments, reason = "the job, its printer and the calls a test stands in for")]
fn draw_on<P: Pages>(
    driver: &impl Driver,
    printer: &str,
    pdf: &[u8],
    job: &Job,
    painter: &mut dyn SheetPainter,
    cancel: &Cancel,
    start: impl FnOnce(&Ready, Check<'_>) -> rgb::Result<P>,
    progress: &mut dyn FnMut(usize, usize),
    rewrites: bool,
) -> Outcome {
    let ready = prepare(pdf, job, printer, driver, rewrites)?;
    painter.open(&ready.pdf)?;
    cancel.check_cancelled()?;
    // The driver completes the settings again when the job's page is made, and can change the color
    // of pages that are gray already.
    let grey = std::cell::Cell::new(dev_mode::grey(&ready.settings));
    let check = |settings: &rgb::DevMode, page: &rgb::Page| {
        let refused = |message: &str| rgb::PrintError::Invalid(message.to_owned());
        keeps(job, settings, rewrites).map_err(refused)?;
        // A shrunk sheet was placed inside the margins.
        let (now, then) = (page.printable, ready.page.printable);
        let margins = job.scaling == Scaling::Exact || same_paper((now.0, now.1), (then.0, then.1)) && same_paper((now.2, now.3), (then.2, then.3));
        if !margins || !same_paper(page.paper, ready.page.paper) || dev_mode::duplex(settings) != dev_mode::duplex(&ready.settings) {
            return Err(refused(CHANGED));
        }
        // Asking for a ticket is slow on some drivers; the settings it was read from need no other.
        if settings.as_bytes() != ready.settings.as_bytes() && copy_sides(job, settings, driver).map_err(|e| refused(&e))? != ready.copies.two_sided {
            return Err(refused(CHANGED));
        }
        grey.set(dev_mode::grey(settings));
        cancel.start_sending().map_err(|e| refused(&e.to_string()))
    };
    let document = start(&ready, &check).map_err(not_sent)?;
    let mut receipt = send(document, &ready, painter, progress)?;
    // The note follows the colour the final DEVMODE prints, not the request: a monochrome result is
    // not noted, and a colour or unnamed one is.
    receipt.message.push_str(crate::ticket::grey_receipt(job, grey.get(), rewrites).receipt());
    Ok(receipt)
}

/// The refusal of settings that no longer fit the sheets as they were placed and ordered.
#[cfg(any(test, windows))]
const CHANGED: &str = "the printer's driver changed the job's paper, margins or sides after it accepted them; nothing was sent";

/// The refusal of several copies in one job when the driver's settings would join them.
#[cfg(any(test, windows))]
const JOINED_COPIES: &str = "the printer's driver settings print several pages per sheet, bind or staple, or do not say clearly which sides they print on, so the copies could come out joined; nothing was sent (print one copy at a time, or change the settings in the printer's Properties)";

/// Whether the driver's `settings` print the copies of `job` on both sides, so that each copy
/// starts on a new sheet. For several copies the driver's ticket of the settings is read too,
/// since it also names choices the driver keeps in its private settings. Two sides in either one
/// count: a blank page too many is better than a copy that starts on the back of another. The
/// error says why the copies cannot share one job.
#[cfg(any(test, windows))]
fn copy_sides(job: &Job, settings: &rgb::DevMode, driver: &impl Driver) -> Result<bool, String> {
    let two_sided = matches!(dev_mode::duplex(settings), Some(Duplex::LongEdge | Duplex::ShortEdge));
    if job.copies <= 1 {
        return Ok(two_sided);
    }
    let ticket = driver.ticket(settings).map_err(|e| {
        format!("whether the printer's driver settings would join the copies could not be read; nothing was sent (print one copy at a time): {e}")
    })?;
    let sides = crate::ticket::one_job_sides(&ticket, false).ok_or(JOINED_COPIES)?;
    Ok(two_sided || sides)
}

/// Whether the driver's `settings` keep what `job` asks for: its sides and color, at full size.
/// The error says what they do not keep.
#[cfg(any(test, windows))]
fn keeps(job: &Job, settings: &rgb::DevMode, rewrites: bool) -> Result<(), &'static str> {
    // A driver without two-sided printing leaves the setting out.
    let kept = match (job.duplex, dev_mode::declared_duplex(settings)) {
        (_, Err(_)) => false,
        (None, _) => true,
        (Some(Duplex::Off), Ok(sides)) => !matches!(sides, Some(Duplex::LongEdge | Duplex::ShortEdge)),
        (asked, Ok(sides)) => sides == asked,
    };
    if !kept {
        return Err("the printer's driver did not keep the job's two-sided setting; nothing was sent");
    }
    let grey = dev_mode::grey(settings);
    // Without the `pdf-rewrite` feature the pages are not converted: a driver that keeps colour
    // prints the job in colour, which the receipt reports, rather than refusing it.
    match job.output_color() {
        Some(OutputColor::Monochrome) if rewrites && !job.grey_pages && grey != Some(true) => {
            Err("the printer's driver did not keep the job's grayscale setting; nothing was sent")
        }
        Some(OutputColor::Color) if grey != Some(false) => Err("the printer's driver did not keep the job's color setting; nothing was sent"),
        _ if dev_mode::scaled(settings) => Err("the printer's driver prints this job at another size than 100%; nothing was sent"),
        _ => Ok(()),
    }
}

#[cfg(any(test, windows))]
fn not_sent(error: rgb::PrintError) -> Failure {
    Failure::not_submitted(error.to_string())
}

/// What a drawn job asks of the printer's driver before it is sent.
#[cfg(any(test, windows))]
trait Driver {
    /// The user's settings for the printer.
    fn settings(&self) -> rgb::Result<rgb::DevMode>;
    /// `settings` as the driver completes them.
    fn merged(&self, settings: &rgb::DevMode) -> rgb::Result<rgb::DevMode>;
    /// The page `settings` print on.
    fn page(&self, settings: &rgb::DevMode) -> rgb::Result<rgb::Page>;
    /// The papers the driver offers by number.
    fn papers(&self) -> rgb::Result<Vec<rgb::Paper>>;
    /// The PrintTicket the driver converts `settings` to, its private choices included.
    fn ticket(&self, settings: &rgb::DevMode) -> Result<String, Error>;
}

/// The installed printer of this name.
#[cfg(windows)]
struct Queue<'a>(&'a str);

#[cfg(windows)]
impl Driver for Queue<'_> {
    fn settings(&self) -> rgb::Result<rgb::DevMode> {
        rgb::user_settings(self.0)
    }
    fn merged(&self, settings: &rgb::DevMode) -> rgb::Result<rgb::DevMode> {
        rgb::merged_settings(self.0, settings)
    }
    fn page(&self, settings: &rgb::DevMode) -> rgb::Result<rgb::Page> {
        rgb::page(self.0, Some(settings))
    }
    fn papers(&self) -> rgb::Result<Vec<rgb::Paper>> {
        rgb::papers(self.0)
    }
    fn ticket(&self, settings: &rgb::DevMode) -> Result<String, Error> {
        crate::windows::settings_ticket(self.0, settings)
    }
}

/// A job the driver has accepted, ready to be sent.
#[cfg(any(test, windows))]
#[derive(Debug)]
struct Ready {
    settings: rgb::DevMode,
    /// The page `settings` print on.
    page: rgb::Page,
    /// The PDF with every sheet turned, and for shrink-to-fit reframed, onto the paper.
    pdf: Vec<u8>,
    /// The sheets in the PDF.
    sheets: usize,
    copies: Repeat,
    /// The pages the job sends.
    pages: usize,
}

/// Settles the job's settings with the driver of `printer` and fits the sheets to its paper.
#[cfg(any(test, windows))]
fn prepare(pdf: &[u8], job: &Job, printer: &str, driver: &impl Driver, rewrites: bool) -> Result<Ready, Failure> {
    let refuse = |e: Error| Failure::not_submitted(e.to_string());
    let read = sheets::read(pdf).map_err(refuse)?;
    // As on the other routes: the painter need not know which annotations print.
    read.check_print_annotations().map_err(refuse)?;
    let first = read.sheets.first().map(sheets::Sheet::size).ok_or_else(|| Failure::not_submitted("the print-ready PDF has no pages"))?;
    if job.scaling == Scaling::Exact {
        sheets::plan(&read.sheets, first, Fit::Exact).map_err(refuse)?;
    }
    let mut settings = match crate::settings_for(job, printer) {
        Some(chosen) => chosen.dev_mode().clone(),
        None => driver.settings().map_err(not_sent)?,
    };
    settings = dev_mode::one_copy(&dev_mode::unscaled(&settings));
    if let Some(duplex) = job.duplex {
        settings = dev_mode::with_duplex(&settings, duplex);
    }
    if let Some(color) = job.output_color() {
        settings = dev_mode::with_color(&settings, color);
    }
    let (settings, page) = on_paper(&settings, first, job, driver, rewrites)?;
    let two_sided = copy_sides(job, &settings, driver).map_err(Failure::not_submitted)?;
    let fit = match job.scaling {
        Scaling::Exact => Fit::Exact,
        Scaling::ShrinkToFit => {
            let (x, y, width, height) = page.printable;
            let margin = [x, y, page.paper.0 - x - width, page.paper.1 - y - height].into_iter().fold(0.0, f64::max);
            if 2.0 * margin >= page.paper.0.min(page.paper.1) {
                return Err(Failure::not_submitted("the printer's margins leave no room for the sheet; nothing was sent"));
            }
            Fit::Shrink { margin }
        }
    };
    let paper = if job.scaling == Scaling::Exact { first } else { page.paper };
    let edits = sheets::plan(&read.sheets, paper, fit).map_err(refuse)?;
    let sheets = read.sheets.len();
    let copies = Repeat { copies: job.copies.clamp(1, 999), two_sided, collate: job.collate };
    let pages = page_count(sheets, copies)
        .filter(|&pages| pages <= MAX_DRAWN_PAGES)
        .ok_or_else(|| Failure::not_submitted(format!("the job would send more than {MAX_DRAWN_PAGES} pages; nothing was sent")))?;
    let pdf = if edits.is_empty() { pdf.to_vec() } else { read.update(&edits).map_err(refuse)? };
    Ok(Ready { settings, page, pdf, sheets, copies, pages })
}

/// Whether two papers are the same but for the rounding to device pixels.
#[cfg(any(test, windows))]
fn same_paper(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= PAPER_TOLERANCE && (a.1 - b.1).abs() <= PAPER_TOLERANCE
}

/// The settings, completed by the driver, that keep the job's choices ([`keeps`]) on paper of
/// `size`, and their page. Without one, shrink-to-fit takes the user's own paper, turned the job's
/// way when the driver can, and an exact job is refused.
#[cfg(any(test, windows))]
fn on_paper(
    settings: &rgb::DevMode,
    size: (f64, f64),
    job: &Job,
    driver: &impl Driver,
    rewrites: bool,
) -> Result<(rgb::DevMode, rgb::Page), Failure> {
    let landscape = size.0 > size.1 + SAME;
    let shrink = job.scaling == Scaling::ShrinkToFit;
    let mut own = None;
    let mut answered = false;
    let mut failed = None;
    // What the driver did not keep on a paper the job could have used.
    let mut dropped = None;
    let papers = driver.papers().unwrap_or_else(|e| {
        log::warn!("the printer's driver does not list its papers; the job's size is asked for by its sides: {e}");
        Vec::new()
    });
    for (request, asked) in dev_mode::paper_requests(settings, size, &papers).iter().enumerate() {
        // The driver can refuse one paper and take the next.
        let answer = driver.merged(asked).and_then(|merged| driver.page(&merged).map(|page| (merged, page)));
        match answer {
            Ok((merged, page)) => {
                answered = true;
                let (width, height) = page.paper;
                let same = same_paper(page.paper, size);
                // The first two requests keep the user's paper.
                let users = shrink && request < 2;
                if !same && !users {
                    continue;
                }
                if let Err(message) = keeps(job, &merged, rewrites) {
                    dropped = dropped.or(Some(message));
                } else if same {
                    return Ok((merged, page));
                } else if own.is_none() || (width > height + SAME) == landscape {
                    own = Some((merged, page));
                }
            }
            Err(e) => failed = Some(e),
        }
    }
    if let Some(own) = own {
        return Ok(own);
    }
    Err(match (dropped, failed) {
        (Some(message), _) => Failure::not_submitted(message),
        (None, Some(e)) if !answered => not_sent(e),
        _ => Failure::not_submitted(format!(
            "the printer's driver offers no paper of {:.2} × {:.2} in for this job; nothing was sent",
            size.0 / 72.0,
            size.1 / 72.0
        )),
    })
}

/// The pages `copies` of `sheets` sheets send, blank backs included. The last copy has no blank
/// back.
#[cfg(any(test, windows))]
fn page_count(sheets: usize, copies: Repeat) -> Option<usize> {
    let blank = usize::from(copies.two_sided && copies.copies > 1 && sheets % 2 == 1);
    (sheets + blank).checked_mul(copies.copies as usize).map(|pages| pages - blank)
}

/// The spooler job the pages go into.
#[cfg(any(test, windows))]
trait Pages {
    fn id(&self) -> u32;
    fn begin(&mut self) -> rgb::Result<rgb::Page>;
    fn paint(&mut self, painter: &mut dyn SheetPainter, sheet: &DrawnSheet) -> Result<(), Error>;
    fn end(&mut self) -> rgb::Result<()>;
    fn cancel(self) -> rgb::Result<()>;
    fn finish(self) -> rgb::Result<()>;
}

#[cfg(windows)]
impl Pages for rgb::Document {
    fn id(&self) -> u32 {
        self.job_id()
    }
    fn begin(&mut self) -> rgb::Result<rgb::Page> {
        self.begin_page(None)
    }
    fn paint(&mut self, painter: &mut dyn SheetPainter, sheet: &DrawnSheet) -> Result<(), Error> {
        painter.paint(sheet, self)
    }
    fn end(&mut self) -> rgb::Result<()> {
        self.end_page()
    }
    fn cancel(self) -> rgb::Result<()> {
        rgb::Document::cancel(self)
    }
    fn finish(self) -> rgb::Result<()> {
        rgb::Document::finish(self)
    }
}

/// Draws every page of `ready` into `document` and ends the job.
#[cfg(any(test, windows))]
fn send(mut document: impl Pages, ready: &Ready, painter: &mut dyn SheetPainter, progress: &mut dyn FnMut(usize, usize)) -> Outcome {
    let id = document.id();
    let in_job = |message: String| gdi_failure(GdiStage::InJob(Some(id)), message, None, 0, 1);
    progress(0, ready.pages);
    for sent in 0..ready.pages {
        if let Err(message) = send_page(&mut document, ready, painter, sent) {
            // A failed GDI call has already closed the job, and its error says what became of it.
            let cancelled = match document.cancel() {
                Ok(()) => "; the job was cancelled".to_owned(),
                Err(rgb::PrintError::Job { detail, .. }) => format!("; cancelling the job failed: {detail}"),
                Err(_) => String::new(),
            };
            return Err(in_job(message + &cancelled));
        }
        progress(sent + 1, ready.pages);
    }
    document.finish().map_err(|e| in_job(e.to_string()))?;
    let message = format!("drew and spooled {} sheet(s) as {} page(s)", ready.sheets, ready.pages);
    Ok(Receipt { message, job_id: Some(JobId::Windows(id)), status: None })
}

/// Draws page `index` of the job, or leaves it blank for the back of a copy's odd last sheet.
#[cfg(any(test, windows))]
fn send_page(document: &mut impl Pages, ready: &Ready, painter: &mut dyn SheetPainter, index: usize) -> Result<(), String> {
    let (sheet, _) = ready.copies.source(ready.sheets, index);
    let copies = (ready.copies.copies > 1).then_some(ready.copies);
    let named = |e: &dyn std::fmt::Display| unnumbered_page(u32::try_from(index).ok(), ready.sheets, copies) + &e.to_string();
    let page = document.begin().map_err(|e| named(&e))?;
    if sheet < ready.sheets {
        document.paint(painter, &DrawnSheet { index: sheet, page }).map_err(|e| named(&e))?;
    }
    document.end().map_err(|e| named(&e))
}

#[cfg(test)]
#[path = "drawn/tests.rs"]
pub(crate) mod tests;
