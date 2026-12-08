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

use std::io::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};

use winprint::printer::{PrinterDevice, WinPdfPrinter};
use winprint::ticket::document::{NS_PSK, OwnedName, PrintCapabilitiesDocument, PrintFeature, PrintTicketDocument, reader::ParsableXmlDocument as _};
use winprint::ticket::{FeatureOptionPack as _, PageMediaSize, PrintCapabilities, PrintTicket, PrintTicketBuilder};

use crate::sheets::{self, Fit, SAME};
use crate::ticket::{self, Paper};
use crate::{Cancel, Error, Job, Printer, Scaling, rgb};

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
/// call crashes the process. Each call takes it for itself and none is made while it is held, so
/// it is never taken twice by one thread.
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
    let xml = capabilities_xml_for(device, user_ticket(device).as_ref()).ok()?;
    ticket::two_sided(std::str::from_utf8(&xml).ok()?)
}

/// What the driver's PrintCapabilities offer for the job options [`ticket::verify_job_options`]
/// checks, for the user's own settings (else the printer's defaults); all unknown when they
/// can't be read.
fn driver_offers(device: &PrinterDevice) -> ticket::Offered {
    capabilities_xml_for(device, user_ticket(device).as_ref())
        .ok()
        .and_then(|xml| String::from_utf8(xml).ok())
        .map_or_else(ticket::Offered::default, |xml| ticket::offered(&xml))
}

/// The signed-in user's own settings for the printer as a job ticket: what they set in its
/// Printing Preferences (`PrintTicket::user_default`). Windows' Print Ticket calls otherwise work
/// from the printer's Printing Defaults, which can hold another label stock, another darkness and
/// no cut (a Zebra ZD500 whose defaults said 4.09 × 3.00 in, darkness 10, while the user had set
/// 2.25 × 1.25 in, darkness 22); every ticket and capabilities request here starts from this one.
/// `None` when the driver won't say, and then the printer's defaults apply as before.
fn user_ticket(device: &PrinterDevice) -> Option<PrintTicket> {
    let _provider = print_ticket_provider();
    PrintTicket::user_default(device).ok()
}

/// The driver's capabilities for the user's settings, else for the printer's defaults.
fn capabilities_for(device: &PrinterDevice, base: Option<&PrintTicket>) -> Result<PrintCapabilities, Error> {
    let xml = capabilities_xml_for(device, base)?;
    Ok(PrintCapabilities { document: PrintCapabilitiesDocument::parse_from_bytes(&xml).map_err(spool_error)? })
}

/// The driver's capabilities document for the user's settings, else for the printer's defaults.
fn capabilities_xml_for(device: &PrinterDevice, base: Option<&PrintTicket>) -> Result<Vec<u8>, Error> {
    let _provider = print_ticket_provider();
    fetch_capabilities_xml(device, base)
}

/// [`capabilities_xml_for`] by a caller that holds the provider.
fn fetch_capabilities_xml(device: &PrinterDevice, base: Option<&PrintTicket>) -> Result<Vec<u8>, Error> {
    base.and_then(|base| PrintCapabilities::fetch_xml_for_ticket(device, Some(base)).ok())
        .map_or_else(|| PrintCapabilities::fetch_xml_for_ticket(device, None), Ok)
        .map_err(spool_error)
}

/// [`crate::is_label_printer`]: the driver's PageOutputColor options, its fixed papers, and the
/// paper of the user's settings ([`ticket::label_shaped`]).
pub(crate) fn is_label_printer(printer: &str) -> bool {
    let Ok(devices) = PrinterDevice::all() else { return false };
    let Some(device) = devices.iter().find(|d| d.name() == printer) else { return false };
    let base = user_ticket(device);
    let Ok(capabilities) = capabilities_for(device, base.as_ref()) else { return false };
    let colour = OwnedName::qualified("PageOutputColor", NS_PSK, Some("psk"));
    let colours: Vec<String> = capabilities.options_for_feature(colour).filter_map(|o| o.name.as_ref().map(|n| n.local_name.clone())).collect();
    let colours: Vec<&str> = colours.iter().map(String::as_str).collect();
    let paper = base.as_ref().and_then(|t| std::str::from_utf8(t.get_xml()).ok()).and_then(ticket::media_size);
    // A paper sized by parameters lists its parameters' defaults, not a paper the printer holds.
    let offered: Vec<(u32, u32)> = capabilities
        .page_media_sizes()
        .filter(|m| m.parameters().is_empty())
        .map(|m| (m.size().width_in_micron(), m.size().height_in_micron()))
        .collect();
    ticket::label_shaped(&colours, paper, &offered)
}

/// Whether the driver's paper `media` is the one named `key`, by namespace and keyword.
fn is_media(media: &PageMediaSize, key: &ticket::Expanded) -> bool {
    media.option().name.as_ref().is_some_and(|n| n.namespace_ref() == key.0.as_deref() && n.local_name == key.1)
}

/// The keyword of the driver's current default paper among `capabilities`' papers, with the size
/// the ticket that chose it sets: the user's settings' paper when the capabilities have it, else
/// an empty ticket merged and validated, which comes back complete at the printer's defaults (the
/// stock a label printer is set up for, an office printer's tray paper); the capabilities fall
/// back to the printer's defaults when the user's can't be read, and then so does the default.
/// `None` when the driver won't say.
fn default_media(
    device: &PrinterDevice,
    base: Option<&PrintTicket>,
    capabilities: &PrintCapabilities,
) -> Option<(ticket::Expanded, Option<(u32, u32)>)> {
    let offered = |key: &ticket::Expanded| capabilities.page_media_sizes().any(|m| is_media(&m, key));
    let chosen = |xml: &str| ticket::media_keyword(xml).map(|key| (key, ticket::media_size(xml)));
    if let Some((key, size)) = base.and_then(|t| std::str::from_utf8(t.get_xml()).ok()).and_then(chosen)
        && offered(&key)
    {
        return Some((key, size));
    }
    let validated = {
        let _provider = print_ticket_provider();
        // The builder closes its provider when it is dropped, before the guard.
        let mut builder = PrintTicketBuilder::new(device).ok()?;
        builder.merge(PrintTicket::from_xml(winprint::ticket::DEFAULT_PRINT_TICKET_XML)).ok()?;
        builder.build().ok()?
    };
    std::str::from_utf8(validated.get_xml()).ok().and_then(chosen)
}

/// What [`driver_ticket`] settled on.
struct DriverTicket {
    /// The ticket the job is printed with.
    ticket: PrintTicket,
    /// The driver's merged and validated ticket: what the driver kept of the job's options
    /// (copies, collation, two-sided, colour), held to them by `ticket::verify_job_options`
    /// whichever ticket is printed with.
    validated: PrintTicket,
    /// The paper, in micrometres.
    paper: (u32, u32),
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
    let converted = {
        let _provider = print_ticket_provider();
        PrintTicket::from_dev_mode(device, settings.dev_mode().as_bytes())
    }
    .map_err(|e| spool_error(format!("the printer's driver could not read the settings chosen in its dialog; choose them again: {e}")))?;
    let xml = std::str::from_utf8(converted.get_xml()).map_err(spool_error)?;
    Ok(Some(PrintTicket::from_xml(ticket::driver_settings_xml(xml, job)?)))
}

/// The settings [`crate::driver_settings_dialog`] opens the driver's dialog on, for the queue
/// named `printer`: the job's earlier choices in that dialog, without what the job decides,
/// when they are for this printer and the driver still reads and merges them, laid over the user's
/// own settings ([`user_ticket`]; the printer's defaults when they can't be read), with the job's
/// copies and collation merged in, validated by the driver and converted to its DEVMODE.
pub(crate) fn settings_seed(job: &Job, printer: &str) -> Result<crate::Seed, Error> {
    let device = select_device(PrinterDevice::all().map_err(spool_error)?, Some(printer), None)?;
    // Earlier settings the driver no longer reads (after a driver update, or restored from an
    // app's own copy) are left out, so the dialog still opens and can replace them.
    let earlier = chosen_settings(&device, job);
    let replaces_unreadable = earlier.is_err();
    let chosen = earlier.ok().flatten();
    let options = ticket::dialog_xml(job)?;
    // Read before the provider is held below: the dialog opens on the user's own settings, as
    // their jobs start from them.
    let user = user_ticket(&device);
    let unreadable = |e: &dyn std::fmt::Display| spool_error(format!("the printer driver's settings could not be read: {e}"));
    let seed = |chosen: Option<PrintTicket>| -> Result<rgb::DevMode, Error> {
        let _provider = print_ticket_provider();
        let seed = {
            let mut builder = PrintTicketBuilder::new(&device).map_err(|e| unreadable(&e))?;
            if let Some(user) = &user {
                builder.merge(user.clone()).map_err(|e| unreadable(&e))?;
            }
            if let Some(chosen) = chosen {
                builder.merge(chosen).map_err(|e| unreadable(&e))?;
            }
            builder.merge(PrintTicket::from_xml(options.clone())).map_err(|e| unreadable(&e))?;
            builder.build().map_err(|e| unreadable(&e))?
        };
        let bytes = seed.to_dev_mode(&device).map_err(|e| unreadable(&e))?;
        let whole = crate::whole_dev_mode(bytes).ok_or_else(|| unreadable(&"the driver's settings are shorter than they say"))?;
        rgb::DevMode::from_bytes(whole).map_err(|e| unreadable(&e))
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

fn driver_ticket(device: &PrinterDevice, job: &Job, sheet: (f64, f64), landscape: bool) -> Result<DriverTicket, Error> {
    let chosen = chosen_settings(device, job)?;
    let chosen_xml = chosen.as_ref().map(|chosen| chosen.get_xml().to_vec());
    // The job starts from the user's own settings, with any chosen for this job in the driver's
    // dialog laid over them; the job's own options are merged over both below.
    let base = match (user_ticket(device), chosen) {
        (Some(user), Some(chosen)) => Some(overlay(&user, &chosen)?),
        (user, chosen) => chosen.or(user),
    };
    let capabilities_xml = {
        let _provider = print_ticket_provider();
        #[cfg(test)]
        hold(job, HELD_TITLE);
        fetch_capabilities_xml(device, base.as_ref())
    }?;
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
    // Which way the sheet lies on the paper: turned when its shape differs from the paper's as the
    // driver feeds it. Office papers are upright, so a sheet wider than tall is turned; a label
    // stock defined across the feed (a Zebra's 2.75 × 1.25 in) is wider than tall itself, so a
    // sheet of that shape lies on it as it is and must not be turned, and an upright sheet must.
    // A sheet that matches none of the driver's papers (shrink to fit) is printed on the driver's
    // default paper, so the turn is judged against that one, at the size the printer holds.
    let fed = wanted.or_else(|| {
        let (key, chosen) = default_media(device, base.as_ref(), &capabilities)?;
        let m = medias.iter().find(|m| is_media(m, &key))?;
        ticket::default_paper_fed((m.size().width_in_micron(), m.size().height_in_micron()), !m.parameters().is_empty(), chosen)
    });
    let turned = ticket::turned(landscape, fed);
    let document_only = ticket::document_duplex_only(capabilities_xml, job.duplex);
    let requested = PrintTicket::from_xml(ticket::ticket_xml_with(job, turned, document_only, ticket::grey_option(capabilities_xml)));
    let mut document = PrintTicketDocument::parse_from_bytes(requested.get_xml()).map_err(spool_error)?;
    if let Some(media) = media {
        let media_ticket: PrintTicket = media.clone().into();
        let media_document = PrintTicketDocument::parse_from_bytes(media_ticket.get_xml()).map_err(spool_error)?;
        document.features.extend(media_document.features);
        document.parameter_inits.extend(media_document.parameter_inits);
    }
    let scaling_name = OwnedName::qualified("PageScaling", NS_PSK, Some("psk"));
    let scaling_offered: Vec<_> = capabilities.options_for_feature(scaling_name.clone()).collect();
    let is_page_scaling = |f: &PrintFeature| f.name.local_name == "PageScaling" && f.name.namespace_ref() == Some(NS_PSK);
    if scaling_offered.is_empty() {
        // A driver without a PageScaling feature (Zebra's ZDesigner label drivers) is not asked
        // for one: asked for None, it answers CustomSquare, which the check below would refuse,
        // though it cannot scale by a feature it doesn't have.
        document.features.retain(|f| !is_page_scaling(f));
    } else if let Some(no_scaling) = scaling_offered.iter().find(|o| o.name.as_ref().is_some_and(|n| n.local_name == "None")) {
        document.features.retain(|f| !is_page_scaling(f));
        document.features.push(PrintFeature {
            name: scaling_name,
            properties: Vec::new(),
            options: vec![(*no_scaling).clone()],
            features: Vec::new(),
        });
    }
    let requested_xml = PrintTicket::from(document).into_xml();
    // The job starts from the user's own settings (stock, darkness, cutter: the driver's private
    // features ride along) and the job's options are merged over them.
    let built = {
        let _provider = print_ticket_provider();
        // The builder closes its provider when it is dropped, before the guard.
        let mut builder = PrintTicketBuilder::new(device).map_err(spool_error)?;
        if let Some(base) = &base {
            builder.merge(base.clone()).map_err(|e| match chosen_xml {
                Some(_) => spool_error(format!("the printer's driver refused the settings chosen in its dialog: {e}")),
                None => spool_error(e),
            })?;
        }
        builder.merge(PrintTicket::from_xml(requested_xml.clone())).map_err(spool_error)?;
        builder.build().map_err(spool_error)?
    };
    let validated = in_drivers_spelling(device, built);
    let xml = std::str::from_utf8(validated.get_xml()).map_err(spool_error)?;
    // The paper the job comes out on is the one in the DEVMODE winprint prints with: the ticket
    // converted on the user's own settings and settled by the driver. The merged ticket is built
    // on the printer's defaults instead, and a driver whose one "User defined" stock is set in
    // the user's Printing Preferences but not in the printer's Printing Defaults (Zebra's) names
    // the defaults' size there while printing on the preferences'. So when the driver settles on
    // the paper asked for, the ticket asked for is the one printed with, and the merged ticket is
    // only held to the rest; otherwise the merged ticket is held to the paper as well. The ticket
    // asked for is laid over the user's settings, so their private features (a cutter, a
    // darkness, a finisher) are printed with too: the spooler merges a job's ticket onto the
    // printer's defaults, not the user's.
    let requested = PrintTicket::from_xml(requested_xml);
    let requested = match &base {
        Some(base) => overlay(base, &requested)?,
        None => requested,
    };
    let dev_mode = {
        let _provider = print_ticket_provider();
        requested.to_dev_mode(device)
    };
    let settled = dev_mode.ok().and_then(|dev_mode| ticket::devmode_paper(&dev_mode));
    let same = |a: (u32, u32), b: (u32, u32)| a.0.abs_diff(b.0) <= ticket::PAPER_TOLERANCE && a.1.abs_diff(b.1) <= ticket::PAPER_TOLERANCE;
    if let (Some((size, settled_landscape)), Some(want)) = (settled, wanted)
        && (same(size, want) || same(size, (want.1, want.0)))
        && settled_landscape == turned
    {
        ticket::verify_layout(xml, turned, !scaling_offered.is_empty())?;
        verify_chosen(chosen_xml.as_deref(), xml)?;
        return Ok(DriverTicket { ticket: in_drivers_spelling(device, requested), validated, paper: size });
    }
    let paper = ticket::verify_ticket(xml, wanted, turned, !scaling_offered.is_empty())?;
    verify_chosen(chosen_xml.as_deref(), xml)?;
    Ok(DriverTicket { ticket: validated.clone(), validated, paper })
}

/// `over` laid over `base`: each of `over`'s features, parameters and properties replaces
/// `base`'s of the same name, and the rest of `base` is kept.
fn overlay(base: &PrintTicket, over: &PrintTicket) -> Result<PrintTicket, Error> {
    let same = |a: &OwnedName, b: &OwnedName| a.local_name == b.local_name && a.namespace == b.namespace;
    let mut document = PrintTicketDocument::parse_from_bytes(base.get_xml()).map_err(spool_error)?;
    let top = PrintTicketDocument::parse_from_bytes(over.get_xml()).map_err(spool_error)?;
    document.features.retain(|f| !top.features.iter().any(|t| same(&t.name, &f.name)));
    document.features.extend(top.features);
    document.parameter_inits.retain(|p| !top.parameter_inits.iter().any(|t| same(&t.name, &p.name)));
    document.parameter_inits.extend(top.parameter_inits);
    document.properties.retain(|p| !top.properties.iter().any(|t| same(&t.name, &p.name)));
    document.properties.extend(top.properties);
    Ok(PrintTicket::from(document))
}

/// A media type, resolution or quality chosen in the driver's dialog that the driver replaced to
/// resolve a conflict with the job's paper ([`ticket::verify_chosen_options`]).
fn verify_chosen(chosen_xml: Option<&[u8]>, validated: &str) -> Result<(), Error> {
    match chosen_xml {
        Some(chosen) => ticket::verify_chosen_options(std::str::from_utf8(chosen).map_err(spool_error)?, validated),
        None => Ok(()),
    }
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
        // The job's options are judged on the driver's validated ticket, whichever ticket is printed.
        let mut settled = driver_ticket(&device, job, first, landscape)?;
        let xml = std::str::from_utf8(settled.validated.get_xml()).map_err(spool_error)?;
        let mut repeat = None;
        // Jobs of one copy each, for collated copies that can't be one job.
        let mut jobs = 1;
        // The capabilities are read when the ticket lacks a requested value: they tell a driver
        // that dropped it from one that never had the feature. Unreadable stays strict. A driver
        // can also keep a collation it doesn't offer, so collated copies always read them.
        let checked = ticket::verify_job_options(xml, job, count, ticket::Offered::default());
        if checked.is_err() || ticket::collated_copies(job, count) {
            let offered = driver_offers(&device);
            if ticket::repeats_collated(job, count, offered) {
                let single = Job { copies: 1, ..job.clone() };
                settled = driver_ticket(&device, &single, first, landscape)?;
                let xml = std::str::from_utf8(settled.validated.get_xml()).map_err(spool_error)?;
                ticket::verify_job_options(xml, &single, count, offered)?;
                // Two-sided as the driver will print it, the queue's default included.
                let copies = job.copies.clamp(1, 999);
                match ticket::one_job_sides(xml) {
                    Some(two_sided) => repeat = Some(sheets::Repeat { copies, two_sided }),
                    None => jobs = copies,
                }
            } else if checked.is_err() {
                ticket::verify_job_options(xml, job, count, offered)?;
            }
        }
        let DriverTicket { ticket, paper, .. } = settled;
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
                (repeat, jobs) = (None, r.copies);
            }
        }
        if updated.is_none() && !edits.is_empty() {
            updated = Some(read.update(&edits)?);
        }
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
        file.write_all(updated.as_deref().unwrap_or(pdf)).map_err(written)?;
        drop(file);
        let printer = WinPdfPrinter::new(device);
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
        (Some(repeat), _) => format!("spooled {count} sheet(s) {} times, collated", repeat.copies),
        (None, jobs) if jobs > 1 => format!("spooled {count} sheet(s) as {jobs} jobs, one per collated copy"),
        _ => format!("spooled {count} sheet(s)"),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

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
