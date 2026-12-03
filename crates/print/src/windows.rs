//! The Windows spooler, in this process: no PowerShell, script or other program is started, so
//! printing works where scripts are locked down (App Control for Business or AppLocker run
//! PowerShell in Constrained Language Mode; storytold/pdfcraft#1107).
//!
//! The printers come from `EnumPrinters` (local queues and the user's connections, such as
//! `\\server\queue`), the default from `GetDefaultPrinter`, and whether each driver takes
//! two-sided settings from its PrintCapabilities. A job is drawn by the in-box
//! `Windows.Data.Pdf` with Direct2D into the XPS print API, as vectors, and its options (copies,
//! collation, two-sided, colour, paper, orientation, no driver scaling) travel as a PrintTicket
//! that the driver validates before anything is sent. `winprint` and `winsafe` wrap the Win32
//! and WinRT calls, so there is no `unsafe` here.

use std::borrow::Cow;
use std::io::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use winprint::printer::{PrinterDevice, WinPdfPrinter};
use winprint::ticket::document::{NS_PSK, OwnedName, PrintCapabilitiesDocument, PrintFeature, PrintTicketDocument, reader::ParsableXmlDocument as _};
use winprint::ticket::{
    FeatureOptionPack as _, FeatureOptionPackWithPredefined as _, PageMediaSize, PrintCapabilities, PrintTicket, PrintTicketBuilder,
};

use crate::sheets::{self, Fit, SAME};
use crate::ticket::{self, Paper};
use crate::{Cancel, Error, Job, Printer, PrinterPaper, Scaling, dev_mode, rgb};

fn spool_error(e: impl std::fmt::Display) -> Error {
    Error::Spool(e.to_string())
}

/// The user's default printer; `None` when there is none.
pub(crate) fn default_printer() -> Option<String> {
    winsafe::GetDefaultPrinter().ok().filter(|n| !n.is_empty())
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

/// Whether the driver of the queue `name` renders XPS itself (`PRINTER_DRIVER_XPS`); `None`
/// when no queue has that name or its driver can't be read.
pub(crate) fn xps_driver_named(name: &str) -> Option<bool> {
    PrinterDevice::all().ok()?.iter().find(|d| d.name() == name)?.is_xps_driver().ok()
}

/// The papers of the queue `name`'s driver ([`ticket::paper_catalog`]); none when no queue has
/// that name or its PrintCapabilities can't be read.
pub(crate) fn papers_named(name: &str) -> Vec<PrinterPaper> {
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
    let medias: Vec<PageMediaSize> = capabilities.page_media_sizes().collect();
    ticket::paper_catalog(medias.iter().map(|m| ticket::MediaOffer {
        width: m.size().width_in_micron(),
        height: m.size().height_in_micron(),
        display_name: m.display_name(),
        standard_name: m.as_predefined_name().map(|n| format!("{n:?}")),
    }))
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
    let papers = capabilities
        .page_media_sizes()
        .filter(|media| {
            let size = media.size();
            !size.is_roll() && size.width_in_micron() != 0 && size.height_in_micron() != 0
        })
        .take(MAX_CATALOG_PAPERS)
        .enumerate()
        .map(|(index, media)| catalog_paper(&device, media, index < MAX_CATALOG_MARGIN_QUERIES))
        .collect();
    Some(crate::WindowsPaperCatalog { default_key: default_media_key(&device), papers })
}

fn catalog_paper(device: &PrinterDevice, media: PageMediaSize, ask_margins: bool) -> crate::WindowsPaper {
    let size = media.size();
    let (width, height) = (size.width_in_micron(), size.height_in_micron());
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
    let xml = {
        let _provider = print_ticket_provider();
        PrintCapabilities::fetch_xml_for_ticket(device, Some(ticket)).ok()?
    };
    let metrics = ticket::imageable_metrics(std::str::from_utf8(&xml).ok()?)?;
    crate::windows_paper::reported_margins(size, metrics.size, metrics.origin, metrics.extent)
}

fn default_media_key(device: &PrinterDevice) -> Option<String> {
    let ticket = {
        let _provider = print_ticket_provider();
        let mut builder = PrintTicketBuilder::new(device).ok()?;
        builder.merge(PrintTicket::default()).ok()?;
        builder.build().ok()?
    };
    crate::xml::parse(std::str::from_utf8(ticket.get_xml()).ok()?).ok()?;
    let document = PrintTicketDocument::parse_from_bytes(ticket.get_xml()).ok()?;
    let feature = document.features.iter().find(|f| f.name.local_name == "PageMediaSize")?;
    Some(feature.options.first()?.name.as_ref()?.local_name.clone())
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
    // A grayscale job's settings are converted with their public colour set to monochrome, so a
    // colour mode the dialog kept in them doesn't come back as the ticket's colour.
    let dev_mode = if job.grayscale { dev_mode::monochrome(settings.dev_mode()) } else { settings.dev_mode().clone() };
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
        Ok(if job.grayscale { dev_mode::monochrome(&dev_mode) } else { dev_mode })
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

fn driver_ticket(device: &PrinterDevice, job: &Job, sheet: (f64, f64), landscape: bool) -> Result<(PrintTicket, (u32, u32)), Error> {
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
    let papers: Vec<Paper<'_>> = medias
        .iter()
        .map(|m| Paper {
            width: m.size().width_in_micron(),
            height: m.size().height_in_micron(),
            name: m.display_name(),
            keyword: m.option().name.as_ref().is_some_and(|n| n.namespace_ref() == Some(NS_PSK)),
        })
        .collect();
    let media = ticket::matching_paper(&papers, sheet.0, sheet.1).and_then(|i| medias.get(i));
    let wanted = match (media, job.scaling) {
        (Some(m), _) => {
            let size = (m.size().width_in_micron(), m.size().height_in_micron());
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
    let document_only = ticket::document_duplex_only(capabilities_xml, job.duplex);
    let requested = PrintTicket::from_xml(ticket::ticket_xml_with(job, landscape, document_only, ticket::grey_option(capabilities_xml)));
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
    let validated = in_drivers_spelling(device, built);
    let xml = std::str::from_utf8(validated.get_xml()).map_err(spool_error)?;
    let paper = ticket::verify_ticket(xml, wanted, landscape)?;
    // A media type, resolution or quality the driver replaced to resolve a conflict with the job's paper.
    if let Some(chosen_xml) = &chosen_xml {
        ticket::verify_chosen_options(std::str::from_utf8(chosen_xml).map_err(spool_error)?, xml)?;
        ticket::verify_chosen_grey(xml, capabilities_xml, job)?;
    }
    Ok((validated, paper))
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

/// Spool a print-ready PDF. The sheets are read first ([`sheets::read`]); everything that talks
/// to the driver runs on a thread of its own, so WinRT and COM get an apartment of their own
/// whoever calls. Windows.Data.Pdf reads from a path, so the job goes to a file in a private
/// temporary folder (an unpredictable name, only this user's) for as long as the spooler takes
/// it, and the folder is removed however the job ended. Windows answers once the job is in the
/// queue: a paused queue or an offline printer keeps the job there, as with any program.
pub(crate) fn submit_with_progress(pdf: &[u8], job: &Job, progress: &mut dyn FnMut(usize, usize), cancel: &Cancel) -> Result<String, Error> {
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
    let written = |e: std::io::Error| spool_error(format!("the print job could not be written: {e}"));
    let dir = tempfile::Builder::new().prefix("craft-print-").tempdir().map_err(written)?;
    let path = dir.path().join(ticket::job_filename(&job.title));
    let read = &read;
    // The worker is joined before `dir` is dropped: the spooler reads the file.
    let result = crate::progress::run(progress, move |sender| {
        cancel.check_cancelled()?;
        let (grey_pdf, grey_job) = crate::grayscale::prepare(pdf, job, count);
        let grey_sheets = match &grey_pdf {
            Cow::Owned(bytes) => sheets::read(bytes).ok().filter(|s| s.sheets.len() == count && s.check_print_annotations().is_ok()),
            Cow::Borrowed(_) => None,
        };
        let (pdf, job, read) = match (&grey_pdf, &grey_sheets) {
            (Cow::Owned(_), None) => (pdf, job, read),
            _ => (grey_pdf.as_ref(), grey_job.as_ref(), grey_sheets.as_ref().unwrap_or(read)),
        };
        let (mut ticket, mut paper) = driver_ticket(&device, job, first, landscape)?;
        let xml = std::str::from_utf8(ticket.get_xml()).map_err(spool_error)?;
        let mut repeat = None;
        // Jobs of one copy each, for collated copies that can't be one job.
        let mut jobs = 1;
        // The capabilities are read when the ticket lacks a requested value: they tell a driver
        // that dropped it from one that never had the feature. Unreadable stays strict. A
        // driver can accept a collation choice it cannot perform, so read the capabilities
        // for either order whenever collation matters.
        let checked = ticket::verify_job_options(xml, job, count, ticket::Offered::default());
        let ordered = ticket::ordered_copies(job, count);
        if checked.is_err() || ordered {
            let offered = driver_offers(&device);
            if ordered && offered.collate == Some(false) {
                let single = Job { copies: 1, ..job.clone() };
                (ticket, paper) = driver_ticket(&device, &single, first, landscape)?;
                let xml = std::str::from_utf8(ticket.get_xml()).map_err(spool_error)?;
                ticket::verify_job_options(xml, &single, count, offered)?;
                // Two-sided as the driver will print it, the queue's default included.
                let copies = job.copies.clamp(1, 999);
                match ticket::one_job_sides(xml) {
                    Some(two_sided) => repeat = Some(sheets::Repeat { copies, two_sided, collate: job.collate }),
                    None if job.collate => jobs = copies,
                    None => return Err(uncollated_refusal()),
                }
            } else if checked.is_err() {
                ticket::verify_job_options(xml, job, count, offered)?;
            }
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
                if !r.collate {
                    return Err(uncollated_refusal());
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
        let dev_mode = ticket.to_dev_mode(&device).map_err(spool_error)?;
        let xps_driver = device.is_xps_driver().ok();
        let write_job = || -> Result<(), Error> {
            let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(written)?;
            file.write_all(&spool_pdf).map_err(written)
        };
        use crate::postscript::windows as postscript;
        // The driver can stage a PostScript job only when the PDF is already composed into the
        // physical sheets it will send. Leave the established copy expansion cases to XPS.
        let postscript = (xps_driver == Some(false) && repeat.is_none() && jobs == 1)
            .then(postscript::ghostscript)
            .flatten()
            .zip(crate::whole_dev_mode(dev_mode).and_then(|bytes| crate::rgb::DevMode::from_bytes(bytes).ok()))
            .filter(|(_, settings)| crate::rgb::postscript_passthrough(device.name(), Some(settings)) == Ok(true));
        let staged = if let Some((program, settings)) = postscript {
            // Conversion takes place in the same private temporary directory as the XPS input.
            // Release the print ticket provider while the converter runs.
            drop(first.take());
            write_job()?;
            if let Some(prepared) = postscript::prepare(&program, device.name(), settings, &path, (paper, count), job.grayscale, cancel)? {
                cancel.start_sending()?;
                log::info!(target: "craft_print::windows", "submitting via PostScript passthrough");
                let _ = sender.send((0, count));
                prepared
                    .send(device.name(), &job.title, &mut |done| {
                        let _ = sender.send((done, count));
                    })
                    .map_err(spool_error)?;
                return Ok((None, 1));
            }
            log::info!(target: "craft_print::windows", "PostScript preparation failed before submission; using XPS");
            first = Some(print_ticket_provider());
            ticket.to_dev_mode(&device).map_err(spool_error)?;
            true
        } else {
            false
        };
        cancel.start_sending()?;
        if !staged {
            write_job()?;
        }
        let mut printer = WinPdfPrinter::new(device);
        if let Some(dpi) = max_render_dpi(xps_driver) {
            printer.max_render_dpi(dpi);
        }
        let jobs = jobs as usize;
        for copy in 0..jobs {
            // winprint converts the ticket to a DEVMODE through the provider before each job's
            // first progress report, which releases the guard.
            let mut provider = first.take().or_else(|| Some(print_ticket_provider()));
            printer
                .print_with_progress(&path, ticket.clone(), |processed, total| {
                    drop(provider.take());
                    // Page acceptance is distinct from terminal job success. The callback
                    // drains on the submitter's thread, so it can retain non-Send UI state.
                    let (processed, total) = (processed as usize, total as usize);
                    let _ = sender.send((copy * total + processed, jobs * total));
                })
                .map_err(|e| {
                    let mut message = e.to_string();
                    let mut cause = std::error::Error::source(&e);
                    while let Some(source) = cause {
                        message.push_str(&format!(": {source}"));
                        cause = source.source();
                    }
                    if copy > 0 {
                        message = format!("{copy} of {jobs} copies were sent, each as a job of its own, and the next was not: {message}");
                    }
                    spool_error(message)
                })?;
        }
        Ok((repeat, jobs))
    });
    drop(dir);
    Ok(match result? {
        (Some(repeat), _) => {
            let order = if repeat.collate { "collated" } else { "uncollated" };
            format!("spooled {count} sheet(s) {} times, {order}", repeat.copies)
        }
        (None, jobs) if jobs > 1 => format!("spooled {count} sheet(s) as {jobs} jobs, one per collated copy"),
        _ => format!("spooled {count} sheet(s)"),
    })
}

fn uncollated_refusal() -> Error {
    spool_error("the printer's driver has no collation control and the job could not be arranged in uncollated order; nothing was sent")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn pages_for_a_driver_that_does_not_render_xps_are_drawn_at_most_at_300_dpi() {
        assert_eq!(max_render_dpi(Some(false)), Some(300));
        assert_eq!(max_render_dpi(None), Some(300));
        assert_eq!(max_render_dpi(Some(true)), None);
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
