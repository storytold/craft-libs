//! The Windows spooler, in this process: no PowerShell, script or other program is started, so
//! printing works where scripts are locked down (App Control for Business or AppLocker run
//! PowerShell in Constrained Language Mode; storytold/pdfcraft#1107).
//!
//! The printers come from `EnumPrinters` (local queues and the user's connections, such as
//! `\\server\queue`), the default from `GetDefaultPrinter`, and whether each driver takes
//! two-sided settings from its PrintCapabilities. A job is drawn by the in-box
//! `Windows.Data.Pdf` with Direct2D into the XPS print API, as vectors, and its options (copies,
//! collation, two-sided, colour, paper, orientation, no driver scaling) travel as a PrintTicket
//! that the driver validates before anything is sent. A job can ask for the GDI raster route
//! instead ([`crate::WindowsRoute::GdiRaster`]): each page is then drawn as a bitmap on a GDI
//! printer DC created with the ticket's DEVMODE, and the job is followed in the spooler until it
//! prints. `winprint` and `winsafe` wrap the Win32 and WinRT calls, so there is no `unsafe` here.

use std::borrow::Cow;
use std::io::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use winprint::printer::{DxgiPrintContextError, GdiPdfPrinter, GdiPdfPrinterError, JobStatus, PrinterDevice, WinPdfPrinter, WinPdfPrinterError};
use winprint::ticket::document::{
    NS_PSK, OwnedName, PrintCapabilitiesDocument, PrintFeature, PrintTicketDocument, WithScoredProperties as _, reader::ParsableXmlDocument as _,
};
use winprint::ticket::{
    FeatureOptionPack as _, FeatureOptionPackWithPredefined as _, PageMediaSize, PrintCapabilities, PrintTicket, PrintTicketBuilder,
};

use crate::sheets::{self, Fit, SAME};
use crate::submission::{Failure, JobId, NativeStatus, Outcome, Receipt};
use crate::ticket::{self, Paper};
use crate::windows_route::{self, GdiStage, Route};
use crate::{Cancel, Error, Job, Printer, PrinterPaper, Scaling, WindowsPaperChoice, WindowsPaperForm, dev_mode, rgb};

fn spool_error(e: impl std::fmt::Display) -> Error {
    Error::Spool(e.to_string())
}

/// The user's default printer, or `None` when there is none.
pub(crate) fn default_printer() -> Option<String> {
    default_printer_from(winsafe::GetDefaultPrinter)
}

pub(super) fn default_printer_from(mut read: impl FnMut() -> Result<String, winsafe::co::ERROR>) -> Option<String> {
    // winsafe reads the length first and then the name. When the default becomes a printer with a longer name between
    // the two reads, the second one fails, which winsafe reports as `INVALID_PARAMETER`.
    let mut name = read();
    for _ in 0..3 {
        if name != Err(winsafe::co::ERROR::INVALID_PARAMETER) {
            break;
        }
        name = read();
    }
    name.ok().filter(|n| !n.is_empty())
}

/// Keeps two threads of this process out of the Windows PrintTicket provider (`PTOpenProvider`
/// and the calls on its handle) at the same time. When two threads make the process's first calls
/// together, winspool can keep a pointer to a device capabilities cache it has freed, and a later
/// call crashes the process.
static PRINT_TICKET_PROVIDER: Mutex<()> = Mutex::new(());

/// Holds [`PRINT_TICKET_PROVIDER`] until the guard is dropped. A lock that a panicking thread
/// held is taken like any other.
fn print_ticket_provider() -> MutexGuard<'static, ()> {
    PRINT_TICKET_PROVIDER.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn printers() -> Vec<Printer> {
    spooler_list(two_sided)
}

/// The queues and the default without asking any driver: a networked printer asleep in power
/// save can hold its driver's PrintCapabilities query for a long time, and the Print dialog
/// must not wait on it to show the queue (or any other).
pub(crate) fn printer_queues() -> Vec<Printer> {
    spooler_list(|_| None)
}

/// The spooler's queues (`EnumPrinters`, local queues and connections) with the default marked,
/// each given the two-sided support `two_sided` reports for it; empty when the spooler can't list
/// them.
fn spooler_list(two_sided: impl Fn(&PrinterDevice) -> Option<bool>) -> Vec<Printer> {
    match PrinterDevice::all() {
        Ok(devices) => crate::printer_list(devices.iter().map(|d| (d.name().to_string(), two_sided(d))), default_printer().as_deref()),
        Err(_) => Vec::new(),
    }
}

/// [`two_sided`] for the queue named `name` only; `None` when no queue has that name.
pub(crate) fn two_sided_named(name: &str) -> Option<bool> {
    PrinterDevice::all().ok()?.iter().find(|d| d.name() == name).and_then(two_sided)
}

/// Whether the driver of the queue `name` renders XPS itself (`PRINTER_DRIVER_XPS`), from the
/// drivers installed on this computer ([`windows_route::installed_xps_driver`]).
/// `PrinterDevice::is_xps_driver` is for a job only: its `GetPrinterDriver` call can install a
/// missing driver.
pub(crate) fn xps_driver_named(name: &str) -> Option<bool> {
    let devices = PrinterDevice::all().ok()?;
    windows_route::installed_xps_driver(name, devices.iter().map(PrinterDevice::name), |name| {
        Ok(craft_win32::spooler::driver(name)?.map(|driver| driver.xps))
    })
}

/// Whether the driver of the queue `name` renders XPS itself, as [`submit_observing`] asks it for a
/// job. Windows can install a missing driver during the call.
pub(crate) fn xps_driver_for_job(name: &str) -> Option<bool> {
    PrinterDevice::all().ok()?.iter().find(|d| d.name() == name)?.is_xps_driver().ok()
}

/// Whether the driver of the queue `name` offers the colour option an explicit colour request asks
/// for ([`ticket::Offered::color_option`]); `None` when no queue has that name or its
/// PrintCapabilities can't be read.
pub(crate) fn offers_color_named(name: &str) -> Option<bool> {
    PrinterDevice::all().ok()?.iter().find(|d| d.name() == name).and_then(|d| driver_offers(d).color_option)
}

/// The papers of the queue `name`'s driver ([`ticket::paper_catalog`]); none when no queue has
/// that name or its PrintCapabilities can't be read.
pub(crate) fn papers_named(name: &str) -> Vec<PrinterPaper> {
    let media = media_options_named(name);
    ticket::paper_catalog(media_offers(&media))
}

pub(crate) fn paper_choices_named(printer: &str) -> Vec<WindowsPaperChoice> {
    paper_choices(printer, &media_options_named(printer))
}

/// The choices of the queue `printer` whose driver has the paper options `media`.
fn paper_choices(printer: &str, media: &[PageMediaSize]) -> Vec<WindowsPaperChoice> {
    let mut papers: Vec<WindowsPaperChoice> = Vec::new();
    for (option, offer) in media.iter().zip(media_offers(media)) {
        // A form has both of its sides from the driver; a paper with one is used by its size.
        let complete = media_micrometres(option) == (offer.width, offer.height);
        let Some(paper) = offer.paper() else { continue };
        let form = paper_identity(option)
            .filter(|_| complete)
            .filter(|identity| media.iter().filter(|option| paper_identity(option).as_ref() == Some(identity)).count() == 1)
            .map(|(namespace, name)| WindowsPaperForm {
                printer: printer.into(),
                namespace: namespace.into(),
                name: name.into(),
                display_name: option.display_name().map(str::to_string),
                size: media_micrometres(option),
            });
        if form.is_some() || !papers.iter().any(|entry| entry.form.is_none() && ticket::same_display_paper(&entry.paper, &paper)) {
            papers.push(WindowsPaperChoice { paper, form });
        }
    }
    papers
}

fn media_options_named(name: &str) -> Vec<PageMediaSize> {
    let Ok(devices) = PrinterDevice::all() else { return Vec::new() };
    let Some(device) = devices.iter().find(|d| d.name() == name) else { return Vec::new() };
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, None)
    };
    let Ok(document) = xml.map_err(spool_error).and_then(|xml| PrintCapabilitiesDocument::parse_from_bytes(&xml).map_err(spool_error)) else {
        return Vec::new();
    };
    let capabilities = PrintCapabilities { document };
    capabilities.page_media_sizes().collect()
}

fn media_micrometres(media: &PageMediaSize) -> (u32, u32) {
    let size = media.size();
    (size.width_in_micron(), size.height_in_micron())
}

/// The driver's paper options, with the standard size for one it gives one side of
/// ([`ticket::completed_sizes`]).
fn media_offers(media: &[PageMediaSize]) -> Vec<ticket::MediaOffer<'_>> {
    let mut offers: Vec<ticket::MediaOffer<'_>> = media
        .iter()
        .map(|m| {
            let (width, height) = media_micrometres(m);
            ticket::MediaOffer { width, height, display_name: m.display_name(), standard_name: m.as_predefined_name().map(|n| format!("{n:?}")) }
        })
        .collect();
    let papers: Vec<Paper<'_>> = media.iter().map(media_paper).collect();
    for (index, (width, height)) in ticket::completed_sizes(&papers, |index| readable_keyword(&media[index])) {
        (offers[index].width, offers[index].height) = (width, height);
    }
    offers
}

/// The option as a job compares it with its sheet ([`ticket::matching_paper`]).
fn media_paper(m: &PageMediaSize) -> Paper<'_> {
    let (width, height) = media_micrometres(m);
    Paper { width, height, name: m.display_name(), keyword: paper_identity(m).is_some_and(|(namespace, _)| namespace == NS_PSK) }
}

/// The option's Print Schema keyword, if it has no Print Schema `PSWidth` or `PSHeight` scored
/// property and every supplied media side is a whole number independent of the ticket.
fn readable_keyword(m: &PageMediaSize) -> Option<&str> {
    if ["PSWidth", "PSHeight"].into_iter().any(|side| m.option().get_scored_property(side, Some(NS_PSK)).is_some()) {
        return None;
    }
    let readable = ["MediaSizeWidth", "MediaSizeHeight"].into_iter().all(|side| {
        m.option()
            .get_scored_property(side, Some(NS_PSK))
            .is_none_or(|side| side.parameter_ref.is_none() && side.value.as_ref().and_then(|value| value.integer()).is_some())
    });
    paper_identity(m).filter(|(namespace, _)| readable && *namespace == NS_PSK).map(|(_, keyword)| keyword)
}

fn paper_identity(media: &PageMediaSize) -> Option<(&str, &str)> {
    let name = media.option().name.as_ref()?;
    Some((name.namespace_ref()?, &name.local_name))
}

fn resolve_paper_form<'a>(
    medias: &'a [PageMediaSize],
    form: &WindowsPaperForm,
    printer: &str,
    sheet: (f64, f64),
    scaling: Scaling,
) -> Result<&'a PageMediaSize, Error> {
    if form.printer() != printer {
        return Err(spool_error("the selected paper form belongs to another printer; choose a form from this printer"));
    }
    let mut matches = medias.iter().filter(|media| paper_identity(media) == Some((form.namespace.as_str(), form.name.as_str())));
    let media = matches
        .next()
        .filter(|media| media_micrometres(media) == form.size && media.display_name() == form.display_name.as_deref() && matches.next().is_none())
        .ok_or_else(|| spool_error("the printer no longer offers the selected paper form; refresh the printer's papers and choose again"))?;
    if scaling == Scaling::Exact {
        let distance =
            |points, micrometres| ticket::micrometres(points).is_some_and(|side| side.abs_diff(micrometres) <= crate::windows_paper::PAPER_TOLERANCE);
        let (width, height) = form.size;
        if !(distance(sheet.0, width) && distance(sheet.1, height) || distance(sheet.0, height) && distance(sheet.1, width)) {
            return Err(spool_error("the selected paper form does not match the document's sheet size; choose matching paper or fit the sheets"));
        }
    }
    Ok(media)
}

/// The most dots per inch a page is drawn at for a driver that renders XPS itself (`Some(true)`),
/// does not (`Some(false)`), or could not be asked (`None`); `None` is no limit.
///
/// A driver that does not render XPS (a v3 driver: most "Universal" PCL and PostScript drivers)
/// gets its job only after Windows converts the XPS that Direct2D writes into GDI, page by page.
/// Since pages are drawn at the job's resolution (storytold/winprint.rs#19, #761), whatever is
/// rasterized reaches that conversion with four times the pixels at 600 dpi as at 300, and on a
/// v3 Konica Minolta Universal PCL driver jobs printed only their first pages (#4864). 300 dpi
/// keeps images and rasterized text sharp on paper; Microsoft recommends no more for printed rasters
/// (<https://learn.microsoft.com/windows/win32/direct2d/improving-direct2d-performance>).
/// Vector content and text are not drawn at a resolution and stay at the printer's own.
fn max_render_dpi(xps_driver: Option<bool>) -> Option<u32> {
    match xps_driver {
        Some(true) => None,
        Some(false) | None => Some(winprint::printer::GDI_DRIVER_MAX_RASTER_DPI),
    }
}

#[cfg(test)]
thread_local! {
    /// The driver capability queries printer discovery made on this thread, so a test can show
    /// that [`printer_queues`] makes none.
    pub(crate) static CAPABILITY_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the printer's driver takes two-sided settings: its PrintCapabilities offer a two-sided
/// option for the feature the job's ticket sets. `None` when the capabilities can't be read. A
/// driver without one cannot confirm an explicit two-sided request, which is refused before submission.
fn two_sided(device: &PrinterDevice) -> Option<bool> {
    #[cfg(test)]
    CAPABILITY_QUERIES.with(|n| n.set(n.get().saturating_add(1)));
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, None)
    }
    .ok()?;
    ticket::two_sided(std::str::from_utf8(&xml).ok()?)
}

/// What the driver's PrintCapabilities offer for the job options [`ticket::verify_job_options`]
/// checks; all unknown when they can't be read.
fn driver_offers(device: &PrinterDevice) -> ticket::Offered {
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, None)
    };
    xml.ok().and_then(|xml| String::from_utf8(xml).ok()).map_or_else(ticket::Offered::default, |xml| ticket::offered(&xml))
}

/// The queue the job goes to: the one asked for, else the default. Never another one: a job
/// for a queue that has gone must not come out of a different printer.
fn select_device(devices: Vec<PrinterDevice>, requested: Option<&str>, default: Option<&str>) -> Result<PrinterDevice, Error> {
    let name = requested.or(default).ok_or_else(|| spool_error("there is no default printer; choose a printer"))?;
    devices
        .into_iter()
        .find(|p| p.name() == name)
        .ok_or_else(|| spool_error(format!("the printer is not available: {name} (reopen Print to refresh the list)")))
}

/// At most one bounded set of media and margin queries per catalog, as in CadCraft #2171.
const MAX_CATALOG_PAPERS: usize = 256;
const MAX_CATALOG_MARGIN_QUERIES: usize = 64;

pub(crate) fn paper_catalog(name: &str) -> Option<crate::WindowsPaperCatalog> {
    let device = select_device(PrinterDevice::all().ok()?, Some(name), None).ok()?;
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(&device, None).ok()?
    };
    crate::xml::parse(std::str::from_utf8(&xml).ok()?).ok()?;
    let capabilities = PrintCapabilities { document: PrintCapabilitiesDocument::parse_from_bytes(&xml).ok()? };
    let media: Vec<PageMediaSize> = capabilities.page_media_sizes().collect();
    let sizes: Vec<(u32, u32)> = media_offers(&media).iter().map(|offer| (offer.width, offer.height)).collect();
    let papers = media
        .into_iter()
        .zip(sizes)
        .filter(|(_, (width, height))| *width != 0 && *height != 0)
        .take(MAX_CATALOG_PAPERS)
        .enumerate()
        .map(|(index, (media, size))| catalog_paper(&device, media, size, index < MAX_CATALOG_MARGIN_QUERIES))
        .collect();
    Some(crate::WindowsPaperCatalog { default_key: default_media_key(&device), papers })
}

/// The sizes the queue `name`'s driver lists ([`ticket::paper_sizes::paper_sizes`]): one query of
/// its capabilities, and one of the user's default settings when it has a custom size.
pub(crate) fn paper_sizes(name: &str) -> Option<Vec<crate::WindowsPaperSize>> {
    let device = select_device(PrinterDevice::all().ok()?, Some(name), None).ok()?;
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(&device, None).ok()?
    };
    ticket::paper_sizes::paper_sizes(std::str::from_utf8(&xml).ok()?, || {
        let ticket = {
            let _provider = print_ticket_provider();
            // This user's Printing Preferences, or the printer's defaults when Windows gives none for
            // the user (winprint makes that choice). An error here is the driver not answering for
            // those settings. The custom size is then left out: `default_for` could give the size
            // of other settings.
            PrintTicket::user_default(&device).ok()?
        };
        String::from_utf8(ticket.get_xml().to_vec()).ok()
    })
}

fn catalog_paper(device: &PrinterDevice, media: PageMediaSize, (width, height): (u32, u32), ask_margins: bool) -> crate::WindowsPaper {
    let key = media.option().name.as_ref().map(|name| name.local_name.clone()).unwrap_or_default();
    let name = media.display_name().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(&key).to_owned();
    let margins = if ask_margins {
        let ticket = PrintTicket::from(media);
        catalog_printable_area(device, &ticket, (width, height))
    } else {
        None
    };
    crate::WindowsPaper { key, name, width, height, margins }
}

fn catalog_printable_area(device: &PrinterDevice, ticket: &PrintTicket, size: (u32, u32)) -> Option<[f64; 4]> {
    let metrics = imageable_for_ticket(device, ticket)?;
    crate::windows_paper::reported_margins(size, metrics.size, metrics.origin, metrics.extent)
}

fn imageable_for_ticket(device: &PrinterDevice, ticket: &PrintTicket) -> Option<ticket::ImageableMetrics> {
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, Some(ticket)).ok()?
    };
    ticket::imageable_metrics(std::str::from_utf8(&xml).ok()?)
}

pub(crate) fn exact_form_margins(form: &WindowsPaperForm, job: &Job, sheet: (f64, f64)) -> Option<[f64; 4]> {
    if job.scaling != Scaling::Exact {
        return None;
    }
    let size = (ticket::micrometres(sheet.0)?, ticket::micrometres(sheet.1)?);
    let device = select_device(PrinterDevice::all().ok()?, job.printer.as_deref(), default_printer().as_deref()).ok()?;
    let (ticket, _, _) = driver_ticket(&device, job, Some(form), sheet, sheet.0 > sheet.1 + SAME).ok()?;
    let metrics = imageable_for_ticket(&device, &ticket)?;
    crate::windows_paper::exact_margins(size, metrics.size, metrics.origin, metrics.extent)
}

fn default_media_key(device: &PrinterDevice) -> Option<String> {
    let ticket = {
        let _provider = print_ticket_provider();
        let mut builder = PrintTicketBuilder::new(device).ok()?;
        builder.merge(PrintTicket::default()).ok()?;
        builder.build().ok()?
    };
    ticket::selected_paper_form(std::str::from_utf8(ticket.get_xml()).ok()?).ok()?.map(|(_, local)| local)
}

pub(crate) fn form_from_driver_settings(settings: &crate::DriverSettings) -> Option<(String, String)> {
    let device = select_device(PrinterDevice::all().ok()?, Some(settings.printer()), None).ok()?;
    let ticket = {
        let _provider = print_ticket_provider();
        PrintTicket::from_dev_mode(&device, settings.dev_mode().as_bytes()).ok()?
    };
    ticket::selected_paper_form(std::str::from_utf8(ticket.get_xml()).ok()?).ok()?
}

/// The PrintTicket XML the driver of the queue named `printer` converts `settings` to.
pub(crate) fn settings_ticket(printer: &str, settings: &rgb::DevMode) -> Result<String, Error> {
    let device = select_device(PrinterDevice::all().map_err(spool_error)?, Some(printer), None)?;
    let ticket = {
        let _provider = print_ticket_provider();
        PrintTicket::from_dev_mode(&device, settings.as_bytes()).map_err(spool_error)?
    };
    std::str::from_utf8(ticket.get_xml()).map(str::to_owned).map_err(spool_error)
}

/// The ticket the driver accepted: [`ticket::ticket_xml_with`] with the driver's own paper option for
/// `sheet` (its exact option, so a vendor's sizes survive; a ticket with dimensions only can come
/// back as Letter) and its own "no scaling" option, merged and validated against the printer's
/// capabilities. For exact size the driver must have that paper; for shrink-to-fit without one,
/// its default paper is used. Returns the ticket and its paper in micrometres. Refused when the
/// driver changed the paper, the orientation or the scaling: then nothing is sent, rather than a
/// job at the wrong size.
/// The title of a test job that [`HELD_DRIVER`] holds in its capability query.
#[cfg(test)]
pub(crate) const HELD_TITLE: &str = "held by its driver";
/// The title of a test job that [`HELD_DRIVER`] holds in its DEVMODE conversion, the last driver
/// call before it is sent.
#[cfg(test)]
pub(crate) const HELD_CONVERSION_TITLE: &str = "held in its conversion";

/// A test stands in for a driver that doesn't answer (a sleeping printer): the job titled
/// [`HELD_TITLE`] or [`HELD_CONVERSION_TITLE`] says it has reached that driver call, then waits
/// there, holding the provider like a real call, until released.
#[cfg(test)]
#[allow(clippy::type_complexity)]
pub(crate) static HELD_DRIVER: std::sync::Mutex<Option<(std::sync::mpsc::Sender<()>, std::sync::mpsc::Receiver<()>)>> = std::sync::Mutex::new(None);

/// Holds the job titled `title` in [`HELD_DRIVER`], once, if a test set it.
#[cfg(test)]
fn hold(job: &Job, title: &str) {
    if job.title == title
        && let Some((entered, release)) = HELD_DRIVER.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
    {
        let _ = entered.send(());
        let _ = release.recv();
    }
}

/// The job's [`Job::driver_settings`] as a ticket for `device`, without what the job's own ticket
/// decides ([`ticket::driver_settings_xml`]); `None` when the job has none, or has settings
/// chosen for another printer ([`crate::settings_for`]).
fn chosen_settings(device: &PrinterDevice, job: &Job) -> Result<Option<PrintTicket>, Error> {
    let Some(settings) = crate::settings_for(job, device.name()) else { return Ok(None) };
    // Override the public colour field before the driver converts its opaque settings.
    let dev_mode = job.output_color().map_or_else(|| settings.dev_mode().clone(), |color| dev_mode::with_color(settings.dev_mode(), color));
    let converted = {
        let _provider = print_ticket_provider();
        PrintTicket::from_dev_mode(device, dev_mode.as_bytes())
    }
    .map_err(|e| spool_error(format!("the printer's driver could not read the settings chosen in its dialog; choose them again: {e}")))?;
    let xml = std::str::from_utf8(converted.get_xml()).map_err(spool_error)?;
    Ok(Some(PrintTicket::from_xml(ticket::driver_settings_xml(xml, job)?)))
}

/// The settings [`crate::driver_settings_dialog`] opens the driver's dialog on, for the queue
/// named `printer`: the job's earlier choices in that dialog, without what the job decides,
/// when they are for this printer and the driver still reads and merges them, else the settings the driver
/// gives a new job, with the job's copies and collation merged in, validated by the driver and
/// converted to its DEVMODE.
pub(crate) fn settings_seed(job: &Job, printer: &str) -> Result<crate::Seed, Error> {
    let device = select_device(PrinterDevice::all().map_err(spool_error)?, Some(printer), None)?;
    // Earlier settings the driver no longer reads (after a driver update, or restored from an
    // app's own copy) are left out, so the dialog still opens and can replace them.
    let earlier = chosen_settings(&device, job);
    let replaces_unreadable = earlier.is_err();
    let chosen = earlier.ok().flatten();
    // The grey the driver lists (`Grayscale` or `Monochrome`), so a grayscale job's dialog opens on grey.
    let grey = if job.grayscale {
        let capabilities = {
            let _provider = print_ticket_provider();
            PrintCapabilities::fetch_xml_for_ticket(&device, None)
        };
        capabilities.ok().and_then(|xml| String::from_utf8(xml).ok()).map_or(ticket::Grey::Monochrome, |xml| ticket::grey_option(&xml))
    } else {
        ticket::Grey::Monochrome
    };
    let options = ticket::dialog_xml(job, grey)?;
    let unreadable = |e: &dyn std::fmt::Display| spool_error(format!("the printer driver's settings could not be read: {e}"));
    let seed = |chosen: Option<PrintTicket>| -> Result<rgb::DevMode, Error> {
        let _provider = print_ticket_provider();
        let seed = {
            let mut builder = PrintTicketBuilder::new(&device).map_err(|e| unreadable(&e))?;
            if let Some(chosen) = chosen {
                builder.merge(chosen).map_err(|e| unreadable(&e))?;
            }
            builder.merge(PrintTicket::from_xml(options.clone())).map_err(|e| unreadable(&e))?;
            builder.build().map_err(|e| unreadable(&e))?
        };
        let bytes = seed.to_dev_mode(&device).map_err(|e| unreadable(&e))?;
        let whole = crate::whole_dev_mode(bytes).ok_or_else(|| unreadable(&"the driver's settings are shorter than they say"))?;
        let dev_mode = rgb::DevMode::from_bytes(whole).map_err(|e| unreadable(&e))?;
        Ok(match job.output_color() {
            Some(color) => dev_mode::with_color(&dev_mode, color),
            None => dev_mode,
        })
    };
    // Earlier settings the driver reads but then refuses to merge or convert back are left out
    // the same way; an error with the job's own options alone is returned.
    let had_earlier = chosen.is_some();
    match seed(chosen) {
        Ok(dev_mode) => Ok(crate::Seed { dev_mode, replaces_unreadable }),
        Err(_) if had_earlier => Ok(crate::Seed { dev_mode: seed(None)?, replaces_unreadable: true }),
        Err(e) => Err(e),
    }
}

/// Some providers change a supported Monochrome selection back to Color when merging options.
/// Try the public DEVMODE colour field on the already validated ticket. Accept the retry only
/// when the resulting ticket retains the requested mode and all the other driver bytes, including
/// the private settings the dialog chose (for example Secure Print).
fn retry_monochrome(device: &PrinterDevice, validated: &PrintTicket) -> Option<PrintTicket> {
    let _provider = print_ticket_provider();
    let base = rgb::DevMode::from_bytes(crate::whole_dev_mode(validated.to_dev_mode(device).ok()?)?).ok()?;
    let expected = dev_mode::with_color(&base, crate::OutputColor::Monochrome);
    if dev_mode::grey(&expected) != Some(true) {
        return None;
    }
    let retry = PrintTicket::from_dev_mode(device, expected.as_bytes()).ok()?;
    if !ticket::ticket_is_grey(std::str::from_utf8(retry.get_xml()).ok()?).ok()? {
        return None;
    }
    let converted = crate::whole_dev_mode(retry.to_dev_mode(device).ok()?)?;
    (converted.as_slice() == expected.as_bytes()).then_some(retry)
}

fn driver_ticket(
    device: &PrinterDevice,
    job: &Job,
    form: Option<&WindowsPaperForm>,
    sheet: (f64, f64),
    landscape: bool,
) -> Result<(PrintTicket, (u32, u32), bool), Error> {
    let chosen = chosen_settings(device, job)?;
    let chosen_xml = chosen.as_ref().map(|chosen| chosen.get_xml().to_vec());
    let capabilities_xml = {
        let _provider = print_ticket_provider();
        #[cfg(test)]
        hold(job, HELD_TITLE);
        PrintCapabilities::fetch_xml_for_ticket(device, None)
    }
    .map_err(spool_error)?;
    let capabilities = PrintCapabilities { document: PrintCapabilitiesDocument::parse_from_bytes(&capabilities_xml).map_err(spool_error)? };
    let capabilities_xml = std::str::from_utf8(&capabilities_xml).map_err(spool_error)?;
    let medias: Vec<PageMediaSize> = capabilities.page_media_sizes().collect();
    let media = if let Some(form) = form {
        Some(resolve_paper_form(&medias, form, device.name(), sheet, job.scaling)?)
    } else {
        let papers: Vec<Paper<'_>> = medias.iter().map(media_paper).collect();
        ticket::matching_paper(&papers, sheet.0, sheet.1).and_then(|i| medias.get(i))
    };
    let wanted = match (media, job.scaling) {
        (Some(m), _) => {
            let size = media_micrometres(m);
            // INV-6: a driver that keeps one side of the paper metric in its DEVMODE extension
            // (storytold/craft-libs#7230) reports a zero side; the wanted size then is the sheet
            // the job asked for, not the zero record, which would poison the cross-check and hand
            // `sheets::plan` a width of zero.
            if size.0 == 0 || size.1 == 0 {
                match (ticket::micrometres(sheet.0), ticket::micrometres(sheet.1)) {
                    (Some(w), Some(h)) => Some((w, h)),
                    _ => {
                        return Err(spool_error(format!(
                            "{} has no {:.2} × {:.2} inch paper; choose a paper size it has, or add this one in its driver",
                            device.name(),
                            sheet.0 / 72.0,
                            sheet.1 / 72.0
                        )));
                    }
                }
            } else {
                Some(size)
            }
        }
        (None, Scaling::ShrinkToFit) => None,
        (None, Scaling::Exact) => {
            return Err(spool_error(format!(
                "{} has no {:.2} × {:.2} inch paper; choose a paper size it has, or add this one in its driver",
                device.name(),
                sheet.0 / 72.0,
                sheet.1 / 72.0
            )));
        }
    };
    let requested = PrintTicket::from_xml(ticket::driver_xml(job, landscape, capabilities_xml)?);
    let mut document = PrintTicketDocument::parse_from_bytes(requested.get_xml()).map_err(spool_error)?;
    if let Some(media) = media {
        let media_ticket: PrintTicket = media.clone().into();
        let media_document = PrintTicketDocument::parse_from_bytes(media_ticket.get_xml()).map_err(spool_error)?;
        document.features.extend(media_document.features);
        document.parameter_inits.extend(media_document.parameter_inits);
    }
    let scaling_name = OwnedName::qualified("PageScaling", NS_PSK, Some("psk"));
    if let Some(no_scaling) = capabilities.options_for_feature(scaling_name.clone()).find(|o| o.name.as_ref().is_some_and(|n| n.local_name == "None"))
    {
        document.features.retain(|f| !(f.name.local_name == "PageScaling" && f.name.namespace_ref() == Some(NS_PSK)));
        document.features.push(PrintFeature { name: scaling_name, properties: Vec::new(), options: vec![no_scaling.clone()], features: Vec::new() });
    }
    let built = {
        let _provider = print_ticket_provider();
        // The builder closes its provider when it is dropped, before the guard.
        let mut builder = PrintTicketBuilder::new(device).map_err(spool_error)?;
        // The driver dialog's settings first, so the job's own options are merged over them.
        if let Some(chosen) = chosen {
            builder.merge(chosen).map_err(|e| spool_error(format!("the printer's driver refused the settings chosen in its dialog: {e}")))?;
        }
        builder.merge(PrintTicket::from(document)).map_err(spool_error)?;
        builder.build().map_err(spool_error)?
    };
    let mut validated = in_drivers_spelling(device, built);
    if let Some(chosen_xml) = &chosen_xml
        && job.grayscale
        && ticket::offered(capabilities_xml).grey == Some(true)
        && !ticket::ticket_is_grey(std::str::from_utf8(validated.get_xml()).map_err(spool_error)?)?
        && let Some(retry) = retry_monochrome(device, &validated)
    {
        let xml = std::str::from_utf8(retry.get_xml()).map_err(spool_error)?;
        let original = std::str::from_utf8(chosen_xml).map_err(spool_error)?;
        if ticket::verify_ticket(xml, wanted, landscape).is_ok() && ticket::verify_chosen_options(original, xml).is_ok() {
            validated = retry;
        }
    }
    let xml = std::str::from_utf8(validated.get_xml()).map_err(spool_error)?;
    if let Some(form) = form {
        ticket::verify_paper_form(xml, &form.namespace, &form.name)?;
    }
    let paper = ticket::verify_ticket(xml, wanted, landscape)?;
    // A media type, resolution or quality the driver replaced to resolve a conflict with the job's paper.
    let neutral_content_only = if let Some(chosen_xml) = &chosen_xml {
        ticket::verify_chosen_options(std::str::from_utf8(chosen_xml).map_err(spool_error)?, xml)?;
        ticket::verify_chosen_grey(xml, capabilities_xml, job)?
    } else {
        false
    };
    Ok((validated, paper, neutral_content_only))
}

/// The ticket with the driver's vendor namespaces under the prefixes the driver declares them with
/// ([`ticket::respell`]). Windows' merge renames them (`brpsk` to `ns0000`) when the merged ticket
/// uses one of the driver's names, such as its own paper option, and a Brother driver then fails
/// every page of the job with 0x80040003. The driver's prefixes are those of its own default ticket
/// (an empty one, validated). The ticket as it is when they can't be read.
fn in_drivers_spelling(device: &PrinterDevice, ticket: PrintTicket) -> PrintTicket {
    let spelled = (|| {
        let _provider = print_ticket_provider();
        let mut builder = PrintTicketBuilder::new(device).ok()?;
        builder.merge(PrintTicket::from_xml(ticket::empty_ticket())).ok()?;
        let own = builder.build().ok()?;
        ticket::respell(std::str::from_utf8(ticket.get_xml()).ok()?, std::str::from_utf8(own.get_xml()).ok()?)
    })();
    spelled.map_or(ticket, PrintTicket::from_xml)
}

/// The widest unprintable margin of the ticket's paper, in points; 0 when the driver doesn't say.
fn imageable_margin(device: &PrinterDevice, ticket: &PrintTicket) -> f64 {
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, Some(ticket))
    };
    xml.ok().and_then(|xml| String::from_utf8(xml).ok()).and_then(|xml| ticket::imageable_margin(&xml)).map_or(0.0, ticket::points)
}

/// Sample only the queue already selected for this submission. The same device supplies the
/// ticket and receives every copy, even if the Windows default printer changes meanwhile.
fn job_with_queue_default<'a>(device: &PrinterDevice, job: &'a Job) -> std::borrow::Cow<'a, Job> {
    crate::dev_mode::with_queue_duplex(job, device.name(), || rgb::default_settings(device.name()).map_err(spool_error), || two_sided(device))
}

/// Spool a print-ready PDF. The sheets are read first ([`sheets::read`]); everything that talks
/// to the driver runs on a thread of its own, so WinRT and COM get an apartment of their own
/// whoever calls. Windows.Data.Pdf reads from a path, so the job goes to a file in a private
/// temporary folder (an unpredictable name, only this user's) for as long as the spooler takes
/// it, and the folder is removed however the job ended. Windows answers once the job is in the
/// queue: a paused queue or an offline printer keeps the job there, as with any program. On the
/// GDI raster route ([`crate::WindowsRoute::GdiRaster`]) Windows answers once the spooler reports
/// the job printed or sent to the printer whole, and a job the spooler reports nothing new about
/// for two minutes is reported as an unknown outcome.
pub(crate) fn submit_with_progress(
    pdf: &[u8],
    job: &Job,
    form: Option<&WindowsPaperForm>,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
) -> Outcome {
    submit_observing(pdf, job, form, progress, cancel, |_| {})
}

pub(crate) fn submit_observing(
    pdf: &[u8],
    job: &Job,
    form: Option<&WindowsPaperForm>,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
    observe: fn(Receipt),
) -> Outcome {
    let read = sheets::read(pdf)?;
    read.check_print_annotations()?;
    let count = read.sheets.len();
    let first = read.sheets.first().map(sheets::Sheet::size).ok_or_else(|| spool_error("the print-ready PDF has no pages"))?;
    let landscape = first.0 > first.1 + SAME;
    // Exact size: every sheet must be the first one's size, either way round; checked before
    // the driver is asked anything.
    if job.scaling == Scaling::Exact {
        sheets::plan(&read.sheets, first, Fit::Exact)?;
    }
    let device = select_device(PrinterDevice::all().map_err(spool_error)?, job.printer.as_deref(), default_printer().as_deref())?;
    // This call can install the queue's driver when it is missing. The job needs the driver, and the
    // GDI raster route is refused for a driver that can't be read.
    let xps_driver = device.is_xps_driver().ok();
    let route = windows_route::route(job.windows_route, xps_driver)?;
    let written = |e: std::io::Error| spool_error(format!("the print job could not be written: {e}"));
    let dir = tempfile::Builder::new().prefix("craft-print-").tempdir().map_err(written)?;
    let path = dir.path().join(ticket::job_filename(&job.title));
    let read = &read;
    // The worker is joined before `dir` is dropped: the spooler reads the file.
    let result = crate::progress::run(progress, move |sender| {
        cancel.check_cancelled()?;
        let resolved = job_with_queue_default(&device, job);
        let job = resolved.as_ref();
        let (grey_pdf, grey_job) = crate::grayscale::prepare(pdf, job, count);
        let grey_sheets = match &grey_pdf {
            Cow::Owned(bytes) => sheets::read(bytes).ok().filter(|s| s.sheets.len() == count && s.check_print_annotations().is_ok()),
            Cow::Borrowed(_) => None,
        };
        let (pdf, job, read) = match (&grey_pdf, &grey_sheets) {
            (Cow::Owned(_), None) => (pdf, job, read),
            _ => (grey_pdf.as_ref(), grey_job.as_ref(), grey_sheets.as_ref().unwrap_or(read)),
        };
        let (mut ticket, mut paper, mut neutral_content_only) = driver_ticket(&device, job, form, first, landscape)?;
        let xml = std::str::from_utf8(ticket.get_xml()).map_err(spool_error)?;
        let mut repeat = None;
        let mut keep_one_job = false;
        // Jobs of one copy each, for collated copies that can't be one job.
        let mut jobs = 1;
        // The job the ticket was built for, and the driver's offers once they have been read.
        let mut ticket_job = Cow::Borrowed(job);
        let mut offers = None;
        // The capabilities are read when the ticket lacks a requested value: they tell a driver
        // that dropped it from one that never had the feature. Unreadable stays strict. A
        // driver can accept a copy count or a collation choice it cannot perform, so read the
        // capabilities whenever the job has copies.
        let checked = ticket::verify_job_options(xml, job, count, ticket::Offered::default());
        if checked.is_err() || job.copies > 1 {
            let offered = driver_offers(&device);
            offers = Some(offered);
            keep_one_job = job.copies > 1 && offered.software_copies;
            if ticket::arranges_copies(xml, job, count, offered) {
                let single = Job { copies: 1, ..job.clone() };
                (ticket, paper, neutral_content_only) = driver_ticket(&device, &single, form, first, landscape)?;
                let xml = std::str::from_utf8(ticket.get_xml()).map_err(spool_error)?;
                ticket::verify_job_options(xml, &single, count, offered)?;
                ticket_job = Cow::Owned(single);
                // Two-sided as the driver will print it, the queue's default included. A driver
                // that only lacks collation and names no sides is taken as one-sided.
                let copies = job.copies.clamp(1, 999);
                let collation_only = !keep_one_job && count > 1 && offered.collate == Some(false);
                match ticket::one_job_sides(xml, !collation_only && offered.duplex != Some(false)) {
                    Some(two_sided) => repeat = Some(sheets::Repeat { copies, two_sided, collate: job.collate }),
                    None if (job.collate || count == 1) && !keep_one_job => jobs = copies,
                    None => return Err(copy_order_refusal(keep_one_job)),
                }
            } else if checked.is_err() {
                ticket::verify_job_options(xml, job, count, offered)?;
            }
        }
        if route == Route::Gdi {
            verify_dev_mode(&device, &ticket, &ticket_job, count, paper, landscape, offers)?;
        }
        let (fit, paper) = match job.scaling {
            Scaling::Exact => (Fit::Exact, first),
            Scaling::ShrinkToFit => {
                let (short, long) = (ticket::points(paper.0.min(paper.1)), ticket::points(paper.0.max(paper.1)));
                (Fit::Shrink { margin: imageable_margin(&device, &ticket) }, if landscape { (long, short) } else { (short, long) })
            }
        };
        let edits = sheets::plan(&read.sheets, paper, fit)?;
        let mut updated = None;
        if let Some(r) = repeat {
            updated = read.repeated(&edits, r)?;
            if updated.is_none() {
                if (!r.collate && count > 1) || keep_one_job {
                    return Err(copy_order_refusal(keep_one_job));
                }
                (repeat, jobs) = (None, r.copies);
            }
        }
        if updated.is_none() && !edits.is_empty() {
            updated = Some(read.update(&edits)?);
        }
        let tiled_pdf = crate::image_tiles::spool_copy(updated.as_deref().unwrap_or(pdf), cancel)?;
        let spool_pdf = crate::font_names::spool_copy(&tiled_pdf);
        // The last point before anything reaches the spooler. Until then the job may wait on a
        // driver (a sleeping printer can hold one for long), its own or another job's holding the
        // provider, and a job cancelled meanwhile stops here and is never sent. winprint converts
        // the ticket to a DEVMODE through the driver before it creates the native job, so that
        // conversion is done here first, while the job can still be cancelled; the provider stays
        // held until the first copy's own conversion has run, so no other job comes between them.
        let mut first = Some(print_ticket_provider());
        #[cfg(test)]
        hold(job, HELD_CONVERSION_TITLE);
        ticket.to_dev_mode(&device).map_err(spool_error)?;
        cancel.start_sending()?;
        // Written once sending: a cancelled job leaves no copy of the document behind.
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(written)?;
        file.write_all(&spool_pdf).map_err(written)?;
        drop(file);
        let printer = match route {
            Route::Xps => {
                let mut printer = WinPdfPrinter::new(device);
                if let Some(dpi) = max_render_dpi(xps_driver) {
                    printer.max_render_dpi(dpi);
                }
                RoutePrinter::Xps(printer)
            }
            Route::Gdi => RoutePrinter::Gdi(GdiPdfPrinter::new(device)),
        };
        let jobs = jobs as usize;
        let mut accepted: Option<Receipt> = None;
        for copy in 0..jobs {
            // winprint converts the ticket to a DEVMODE through the provider before each job's
            // first progress report (on the GDI route, before its ticket hook), which releases
            // the guard.
            let mut provider = first.take().or_else(|| Some(print_ticket_provider()));
            // The page of the file that is being printed, for the errors that have no page number.
            let mut printing = None;
            let printer = match &printer {
                RoutePrinter::Xps(printer) => printer,
                RoutePrinter::Gdi(printer) => {
                    let result = printer.print_with_progress_and_ticket_hook(
                        &path,
                        ticket.clone(),
                        || drop(provider.take()),
                        |processed, total| {
                            printing = windows_route::page_after(processed, total);
                            let (processed, total) = (processed as usize, total as usize);
                            let _ = sender.send((copy * total + processed, jobs * total));
                        },
                    );
                    if let Err(mut e) = result {
                        let place = name_gdi_page(&mut e, printing, count, repeat);
                        return Err(windows_route::gdi_failure(gdi_stage(&e), place + &error_chain(&e), gdi_status(&e), copy, jobs));
                    }
                    continue;
                }
            };
            let latest = Arc::new(Mutex::new(None::<(bool, Receipt)>));
            let events = latest.clone();
            let result = printer.print_with_status(
                &path,
                ticket.clone(),
                |processed, total| {
                    drop(provider.take());
                    printing = windows_route::page_after(processed, total);
                    // Page acceptance is distinct from terminal job success. The callback
                    // drains on the submitter's thread, so it can retain non-Send UI state.
                    let (processed, total) = (processed as usize, total as usize);
                    let _ = sender.send((copy * total + processed, jobs * total));
                },
                move |status| {
                    let mut latest = events.lock().unwrap_or_else(PoisonError::into_inner);
                    if latest.as_ref().is_some_and(|(terminal, _)| *terminal) {
                        return;
                    }
                    // Windows PrintDocumentPackageCompletion values 1, 2 and 3 are terminal.
                    let terminal = matches!(status.completion, 1..=3);
                    let receipt = queue_receipt(status);
                    *latest = Some((terminal, receipt.clone()));
                    if receipt.job_id.is_some() {
                        observe(receipt);
                    }
                },
            );
            let latest = latest.lock().unwrap_or_else(PoisonError::into_inner).take().map(|(_, receipt)| receipt);
            if let Err(mut e) = result {
                let status = native_status(&e).or_else(|| latest.as_ref().and_then(|receipt| receipt.status));
                let message = name_page(&mut e, printing, count, repeat) + &error_chain(&e);
                let receipt = latest.filter(|receipt| receipt.job_id.is_some()).or(accepted);
                return Err(if receipt.is_some() || copy > 0 {
                    let receipt =
                        receipt.or_else(|| Some(Receipt::message(format!("{copy} of {jobs} copies reached the queue, each as a job of its own"))));
                    Failure::OutcomeUnknown { message, status, receipt }
                } else if before_queue(&e) {
                    Failure::not_submitted(message).with_status(status)
                } else {
                    Failure::unknown(message).with_status(status)
                });
            }
            if accepted.as_ref().is_none_or(|receipt| receipt.job_id.is_none()) {
                accepted = latest.or(accepted);
            }
        }
        Ok((repeat, jobs, neutral_content_only, accepted))
    });
    drop(dir);
    let (repeat, jobs, neutral_content_only, accepted) = result?;
    let mut message = match (repeat, jobs) {
        (Some(repeat), _) => {
            let order = if repeat.collate { "collated" } else { "uncollated" };
            format!("spooled {count} sheet(s) {} times, {order}", repeat.copies)
        }
        (None, jobs) if jobs > 1 => format!("spooled {count} sheet(s) as {jobs} jobs, one per collated copy"),
        _ => format!("spooled {count} sheet(s)"),
    };
    if route == Route::Gdi {
        message.push_str(" as bitmaps through GDI");
    }
    if neutral_content_only {
        message.push_str(windows_route::COLOR_MODE_KEPT);
    }
    Ok(Receipt { message, ..accepted.unwrap_or_else(|| Receipt::message(String::new())) })
}

fn copy_order_refusal(keep_one_job: bool) -> Failure {
    if keep_one_job {
        return Failure::not_submitted(
            "the printer's driver does not reliably order copies and the copies could not be arranged in one job; nothing was sent",
        );
    }
    Failure::not_submitted("the printer's driver can't print these copies and the job could not be arranged in uncollated order; nothing was sent")
}

fn queue_receipt(status: JobStatus) -> Receipt {
    let id = status.job_id.map(std::num::NonZeroU32::get);
    Receipt {
        message: id.map_or_else(|| "Windows reported package status".into(), |id| format!("Windows queue job {id}")),
        job_id: id.map(JobId::Windows),
        status: Some(NativeStatus::WindowsHResult(status.hresult)),
    }
}

fn before_queue(error: &WinPdfPrinterError) -> bool {
    matches!(
        error,
        WinPdfPrinterError::PdfRendererUnavailable(_)
            | WinPdfPrinterError::DxgiPrintContextError(
                DxgiPrintContextError::PrintTicketError(_)
                    | DxgiPrintContextError::InitializeDirectX(_)
                    | DxgiPrintContextError::StreamNotAllocated
                    | DxgiPrintContextError::NoPackageTarget(_)
            )
    )
}

fn native_status(error: &WinPdfPrinterError) -> Option<NativeStatus> {
    let result = match error {
        WinPdfPrinterError::DxgiPrintContextError(
            DxgiPrintContextError::FailedToCreateEvent(source)
            | DxgiPrintContextError::InitializeDirectX(source)
            | DxgiPrintContextError::NoPackageTarget(source)
            | DxgiPrintContextError::FailedToStartJob(source)
            | DxgiPrintContextError::CompletionFailed(source)
            | DxgiPrintContextError::FailedToClosePrintControl(source),
        ) => source,
        WinPdfPrinterError::PdfRendererUnavailable(source)
        | WinPdfPrinterError::FailedToOpenDocument(source)
        | WinPdfPrinterError::RenderError(source)
        | WinPdfPrinterError::RenderAtResolution { source, .. } => source,
        _ => return None,
    };
    Some(NativeStatus::WindowsHResult(result.code().0))
}

/// The printer one submission sends its copies to, for the route it took.
enum RoutePrinter {
    Xps(WinPdfPrinter),
    Gdi(GdiPdfPrinter),
}

/// Give the page that `error` names its number in the caller's document of `pages` pages, and
/// return the text that goes before the message ([`windows_route::document_page`]). A page's error
/// that has no number of its own is one of the page `printing`
/// ([`windows_route::unnumbered_page`]). Empty for an error that is not a page's.
fn name_page(error: &mut WinPdfPrinterError, printing: Option<u32>, pages: usize, repeat: Option<sheets::Repeat>) -> String {
    let page = match error {
        WinPdfPrinterError::RenderAtResolution { page, .. } => page,
        WinPdfPrinterError::RenderError(_) | WinPdfPrinterError::PageSize { .. } => {
            return windows_route::unnumbered_page(printing, pages, repeat);
        }
        _ => return String::new(),
    };
    let (number, place) = windows_route::document_page(page.saturating_sub(1), pages, repeat);
    *page = number;
    place
}

/// [`name_page`] for the GDI route, whose errors count the file's pages from 0. The number they
/// have afterwards counts from 1, as on the XPS route.
fn name_gdi_page(error: &mut GdiPdfPrinterError, printing: Option<u32>, pages: usize, repeat: Option<sheets::Repeat>) -> String {
    let page = match error {
        GdiPdfPrinterError::UnusableSize(page)
        | GdiPdfPrinterError::AllocationFailed(page, _)
        | GdiPdfPrinterError::StartPageFailed(page, ..)
        | GdiPdfPrinterError::DrawFailed(page, ..)
        | GdiPdfPrinterError::EndPageFailed(page, ..) => page,
        GdiPdfPrinterError::RenderError(_) => return windows_route::unnumbered_page(printing, pages, repeat),
        _ => return String::new(),
    };
    let (number, place) = windows_route::document_page(*page, pages, repeat);
    *page = number;
    place
}

/// An error's message followed by each of its sources' messages, separated by `: `.
fn error_chain(error: &dyn std::error::Error) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(source) = cause {
        message.push_str(&format!(": {source}"));
        cause = source.source();
    }
    message
}

/// Check the DEVMODE that the GDI route prints with. `GdiPdfPrinter` creates its printer DC with
/// the DEVMODE the driver converts `ticket` to, so the DEVMODE is converted back into a ticket and
/// held to the checks the ticket passed: the paper and orientation ([`ticket::verify_ticket`]) and
/// the copies, collation, sides and color of `job` ([`ticket::verify_job_options`]). `paper` is the
/// size the ticket confirmed, in micrometres, and `offers` the driver's offers when they have been
/// read; they are read here when the strict check fails. A conversion that fails or drops an option
/// is refused before anything is sent.
fn verify_dev_mode(
    device: &PrinterDevice,
    ticket: &PrintTicket,
    job: &Job,
    pages: usize,
    paper: (u32, u32),
    landscape: bool,
    offers: Option<ticket::Offered>,
) -> Result<(), Error> {
    let converted = {
        let _provider = print_ticket_provider();
        let dev_mode = ticket.to_dev_mode(device).map_err(spool_error)?;
        PrintTicket::from_dev_mode(device, &dev_mode).map_err(spool_error)?
    };
    let xml = std::str::from_utf8(converted.get_xml()).map_err(spool_error)?;
    ticket::verify_ticket(xml, Some(paper), landscape)?;
    if ticket::verify_job_options(xml, job, pages, offers.unwrap_or_default()).is_err() {
        ticket::verify_job_options(xml, job, pages, offers.unwrap_or_else(|| driver_offers(device)))?;
    }
    Ok(())
}

/// Where a GDI route job stood when `error` ended it. A render error is counted as inside the
/// job, since it can come after `StartDoc`. Only the `Job*` errors carry the spooler job's ID; the
/// page and document errors (`StartPageFailed`, `DrawFailed`, `EndPageFailed`, `EndDocFailed`)
/// carry the page index and the call's return value, so they are inside a job of unknown ID.
fn gdi_stage(error: &GdiPdfPrinterError) -> GdiStage {
    match error {
        GdiPdfPrinterError::OpenDocument(_)
        | GdiPdfPrinterError::PrintTicketError(_)
        | GdiPdfPrinterError::FailedToOpenPrinter(_)
        | GdiPdfPrinterError::StartDocFailed(..) => GdiStage::BeforeJob,
        GdiPdfPrinterError::JobUnreadable { job_id, .. }
        | GdiPdfPrinterError::JobDropped { job_id, .. }
        | GdiPdfPrinterError::JobUnconfirmed { job_id, .. }
        | GdiPdfPrinterError::JobStalled { job_id, .. } => GdiStage::InJob(Some(*job_id)),
        _ => GdiStage::InJob(None),
    }
}

/// The HRESULT of the Windows call that ended a GDI route job, when the error carries one.
fn gdi_status(error: &GdiPdfPrinterError) -> Option<NativeStatus> {
    let result = match error {
        GdiPdfPrinterError::OpenDocument(inner) => return native_status(inner),
        GdiPdfPrinterError::FailedToOpenPrinter(source)
        | GdiPdfPrinterError::RenderError(source)
        | GdiPdfPrinterError::StartDocFailed(_, source)
        | GdiPdfPrinterError::StartPageFailed(_, _, source)
        | GdiPdfPrinterError::DrawFailed(_, _, source)
        | GdiPdfPrinterError::EndPageFailed(_, _, source)
        | GdiPdfPrinterError::EndDocFailed(_, source)
        | GdiPdfPrinterError::JobUnreadable { source, .. } => source,
        _ => return None,
    };
    Some(NativeStatus::WindowsHResult(result.code().0))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    /// Reads the named test queue and validates its Letter ticket through the driver. This
    /// leaves the device settings and job list unchanged.
    #[trial]
    #[ignore]
    fn installed_queue_duplex_default_reaches_the_validated_windows_ticket() {
        let name = std::env::var("CRAFT_PRINT_TEST_PRINTER").unwrap();
        let device = select_device(PrinterDevice::all().unwrap(), Some(&name), None).unwrap();
        let mode = rgb::default_settings(&name).unwrap();
        let declared = crate::dev_mode::duplex(&mode);
        let supported = two_sided(&device);
        let expected = declared.filter(|binding| *binding == crate::Duplex::Off || supported == Some(true));
        let original = Job { printer: Some(name.clone()), ..Job::default() };
        let resolved = job_with_queue_default(&device, &original);
        assert_eq!(resolved.duplex, expected);
        if let Ok(requested) = std::env::var("CRAFT_PRINT_TEST_DUPLEX") {
            assert_eq!(requested, format!("{expected:?}"), "the test queue must expose the requested preference");
        }
        let (ticket, _, _) = driver_ticket(&device, &resolved, None, (612.0, 792.0), false).unwrap();
        let xml = std::str::from_utf8(ticket.get_xml()).unwrap();
        ticket::verify_job_options(xml, &resolved, 1, driver_offers(&device)).unwrap();
        eprintln!("queue={name}, DEVMODE={declared:?}, automatic duplex={supported:?}, validated binding={expected:?}");
    }

    /// Runs on the signed A3 PS-PPD queue. Validate the candidate through both Windows representations.
    #[trial]
    #[ignore]
    fn installed_konica_private_duplex_survives_driver_validation_and_devmode() {
        let name = std::env::var("CRAFT_PRINT_TEST_PRINTER").unwrap();
        let device = select_device(PrinterDevice::all().unwrap(), Some(&name), None).unwrap();
        assert_eq!(two_sided(&device), Some(true));
        let offered = driver_offers(&device);
        assert_eq!(offered.duplex, Some(true));
        for landscape in [false, true] {
            let sheet = if landscape { (792.0, 612.0) } else { (612.0, 792.0) };
            for duplex in [None, Some(crate::Duplex::Off), Some(crate::Duplex::LongEdge), Some(crate::Duplex::ShortEdge)] {
                let job = Job { duplex, printer: Some(name.clone()), ..Job::default() };
                let (ticket, _, _) = driver_ticket(&device, &job, None, sheet, landscape).unwrap();
                let bytes = ticket.to_dev_mode(&device).unwrap();
                let back = PrintTicket::from_dev_mode(&device, &bytes).unwrap();
                for ticket in [&ticket, &back] {
                    let xml = std::str::from_utf8(ticket.get_xml()).unwrap();
                    ticket::verify_job_options(xml, &job, 3, offered).unwrap();
                    assert!(xml.contains("DocumentKMDuplex"));
                    // A fresh A3 queue defaults to two-sided, with no explicit binding.
                    assert_eq!(ticket::one_job_sides(xml, false), Some(duplex != Some(crate::Duplex::Off)));
                }
                eprintln!("signed A3 landscape={landscape} binding={duplex:?} survived driver validation and DEVMODE conversion");
            }
        }
    }

    /// The list of installed drivers gives the answer that the spooler gives for the queue itself.
    /// Only local queues are compared: their drivers are installed already. There can be none.
    #[trial]
    fn a_local_queue_has_the_same_driver_type_in_the_list_of_installed_drivers() {
        for device in PrinterDevice::all().unwrap_or_default().iter().filter(|d| d.is_local() && !d.is_remote()) {
            let spooler = device.is_xps_driver().ok();
            assert_eq!(xps_driver_named(device.name()), spooler, "{}", device.name());
            assert_eq!(xps_driver_for_job(device.name()), spooler, "{}", device.name());
        }
        let missing = "craft-print test: no such printer";
        assert_eq!((xps_driver_named(missing), xps_driver_for_job(missing)), (None, None));
    }

    #[trial]
    fn pages_for_a_driver_that_does_not_render_xps_are_drawn_at_most_at_300_dpi() {
        assert_eq!(max_render_dpi(Some(false)), Some(300));
        assert_eq!(max_render_dpi(None), Some(300));
        assert_eq!(max_render_dpi(Some(true)), None);
    }

    #[trial]
    fn gdi_route_errors_before_start_doc_are_not_sent_and_later_ones_name_their_job() {
        let unreadable = GdiPdfPrinterError::OpenDocument(WinPdfPrinterError::InvalidPath(std::io::Error::other("no such file")));
        assert_eq!(gdi_stage(&unreadable), GdiStage::BeforeJob);
        assert_eq!(gdi_stage(&GdiPdfPrinterError::JobDropped { job_id: 7, status: 0x100 }), GdiStage::InJob(Some(7)));
        assert_eq!(gdi_stage(&GdiPdfPrinterError::JobUnconfirmed { job_id: 8, status: 0 }), GdiStage::InJob(Some(8)));
        assert_eq!(gdi_stage(&GdiPdfPrinterError::JobStalled { job_id: 9, status: 0x8 }), GdiStage::InJob(Some(9)));
        assert_eq!(gdi_stage(&GdiPdfPrinterError::UnusableSize(0)), GdiStage::InJob(None));
    }

    #[trial]
    fn a_printer_that_takes_no_xps_job_was_sent_nothing() {
        // ERROR_NOT_SUPPORTED.
        let refused = || std::io::Error::from_raw_os_error(50);
        for error in [
            WinPdfPrinterError::from(DxgiPrintContextError::NoPackageTarget(refused().into())),
            WinPdfPrinterError::PdfRendererUnavailable(refused().into()),
        ] {
            assert!(before_queue(&error));
            assert_eq!(native_status(&error), Some(NativeStatus::WindowsHResult(0x8007_0032_u32 as i32)));
        }
        assert!(!before_queue(&DxgiPrintContextError::FailedToStartJob(refused().into()).into()));
    }

    #[trial]
    fn a_failed_page_of_arranged_copies_is_named_by_its_page_and_copy_on_both_routes() {
        let repeat = Some(sheets::Repeat { copies: 3, two_sided: false, collate: true });
        // Page 4 of the file is page 2 of the second copy of a document of two pages.
        for (repeat, message) in [(repeat, "Copy 2 of 3: Page 2 could not be drawn"), (None, "Page 4 could not be drawn")] {
            let mut error = WinPdfPrinterError::RenderAtResolution {
                page: 4,
                step: winprint::printer::PageStep::EndDraw,
                render_dpi: (300, 300),
                render_size_px: (2550, 3300),
                source: std::io::Error::from_raw_os_error(5).into(),
            };
            let text = name_page(&mut error, Some(3), if repeat.is_some() { 2 } else { 4 }, repeat) + &error_chain(&error);
            assert!(text.starts_with(message), "{text}");
        }
        // The GDI route counts from 0.
        let gdi = |repeat, pages| {
            let mut error = GdiPdfPrinterError::UnusableSize(3);
            name_gdi_page(&mut error, Some(3), pages, repeat) + &error_chain(&error)
        };
        assert_eq!(gdi(repeat, 2), "Copy 2 of 3: Unusable page or printer size for page 2");
        assert_eq!(gdi(None, 4), "Unusable page or printer size for page 4");
        // An error of the whole job keeps its message.
        let mut error = GdiPdfPrinterError::JobStalled { job_id: 9, status: 0x8 };
        assert_eq!(name_gdi_page(&mut error, Some(3), 2, repeat), "");
    }

    #[trial]
    fn a_page_error_without_a_number_is_named_by_the_page_being_printed_on_both_routes() {
        let repeat = Some(sheets::Repeat { copies: 3, two_sided: false, collate: true });
        let failed = || std::io::Error::from_raw_os_error(5).into();
        for (printing, repeat, place) in [(Some(3), repeat, "Copy 2 of 3: Page 2: "), (Some(1), None, "Page 2: "), (None, repeat, "")] {
            assert_eq!(name_page(&mut WinPdfPrinterError::RenderError(failed()), printing, 2, repeat), place);
            assert_eq!(name_page(&mut WinPdfPrinterError::PageSize { dips: 1.0, scale: 1.0 }, printing, 2, repeat), place);
            assert_eq!(name_gdi_page(&mut GdiPdfPrinterError::RenderError(failed()), printing, 2, repeat), place);
        }
        // Opening the document is not a page's failure.
        assert_eq!(name_page(&mut WinPdfPrinterError::FailedToOpenDocument(failed()), Some(3), 2, repeat), "");
    }

    #[trial]
    fn windows_job_observer_maps_the_native_id_even_before_completion() {
        let native = JobStatus { job_id: std::num::NonZeroU32::new(73), completion: 0, hresult: 0 };
        let notice = queue_receipt(native);
        assert_eq!(notice.job_id, Some(JobId::Windows(73)));
        assert_eq!(notice.status, Some(NativeStatus::WindowsHResult(0)));
    }

    /// The paper options of capabilities that list a full Letter, and A4 with the width 210000 and
    /// this height property.
    fn letter_and_a4(height: &str) -> Vec<PageMediaSize> {
        let side = |name: &str, value: &str| {
            format!(r#"<f:ScoredProperty name="k:MediaSize{name}"><f:Value t:type="x:integer">{value}</f:Value></f:ScoredProperty>"#)
        };
        let option = |key: &str, name: &str, sides: String| {
            format!(
                r#"<f:Option name="k:{key}"><f:Property name="k:DisplayName"><f:Value t:type="x:string">{name}</f:Value></f:Property>{sides}</f:Option>"#
            )
        };
        let letter = option("NorthAmericaLetter", "Letter", side("Width", "215900") + &side("Height", "279400"));
        let a4 = option("ISOA4", "A4", side("Width", "210000") + height);
        let (psf, xsi, xsd) = (ticket::NS_PSF, "http://www.w3.org/2001/XMLSchema-instance", "http://www.w3.org/2001/XMLSchema");
        let xml = format!(
            r#"<f:PrintCapabilities xmlns:f="{psf}" xmlns:k="{NS_PSK}" xmlns:t="{xsi}" xmlns:x="{xsd}" version="1"><f:Feature name="k:PageMediaSize">{letter}{a4}</f:Feature></f:PrintCapabilities>"#
        );
        let document = PrintCapabilitiesDocument::parse_from_bytes(xml.as_bytes()).unwrap();
        PrintCapabilities { document }.page_media_sizes().collect()
    }

    /// Fails when A4 with one side is dropped, gets a form no exact job accepts, or is completed
    /// from a height that can't be read.
    #[trial]
    fn a_standard_paper_with_one_side_is_a_choice_by_its_size_only() {
        let height = |value: &str| format!(r#"<f:ScoredProperty name="k:MediaSizeHeight">{value}</f:ScoredProperty>"#);
        for missing in [String::new(), height(r#"<f:Value t:type="x:integer">0</f:Value>"#)] {
            let choices = paper_choices("Office", &letter_and_a4(&missing));
            let listed: Vec<(&str, bool)> = choices.iter().map(|choice| (choice.paper.name.as_str(), choice.form.is_some())).collect();
            assert_eq!(listed, [("Letter", true), ("A4", false)], "a height of {missing:?}");
            assert_eq!((choices[1].paper.width, choices[1].paper.height), (595.28, 841.89));
        }
        for unread in [r#"<f:Value t:type="x:string">wide</f:Value>"#, r#"<f:ParameterRef name="k:PageMediaSizeMediaSizeHeight"/>"#] {
            assert_eq!(paper_choices("Office", &letter_and_a4(&height(unread))).len(), 1, "{unread}");
        }
        let ps_height = r#"<f:ScoredProperty name="k:PSHeight"><f:ParameterRef name="k:PageMediaSizePSHeight"/></f:ScoredProperty>"#;
        assert_eq!(paper_choices("Office", &letter_and_a4(ps_height)).len(), 1, "{ps_height}");
    }

    #[trial]
    fn one_thread_at_a_time_is_in_the_print_ticket_provider() {
        use std::sync::Barrier;
        use std::sync::atomic::{AtomicUsize, Ordering};
        const THREADS: usize = 12;
        let inside = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let start = Barrier::new(THREADS);
        std::thread::scope(|s| {
            for _ in 0..THREADS {
                s.spawn(|| {
                    start.wait();
                    for _ in 0..20 {
                        let _provider = print_ticket_provider();
                        most.fetch_max(inside.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        inside.fetch_sub(1, Ordering::SeqCst);
                    }
                });
            }
        });
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }
}
