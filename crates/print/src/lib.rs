//! The system print spooler. On macOS and Linux this is CUPS: printers come from `lpstat` — its
//! queues, and the driverless destinations it can print to without one — and jobs are piped to
//! `lp` with the job options (copies, collation, duplex, colour). On Windows the printers come
//! from the spooler and jobs are drawn by the in-box `Windows.Data.Pdf` into the XPS print API
//! with the options as a PrintTicket, all in this process (`windows.rs`): no PowerShell or other
//! program is started, so printing works where scripts are locked down. Other platforms report
//! that printing isn't available yet; the print-ready PDF can still be saved.
#![warn(missing_docs)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

/// Printing in the browser.
#[cfg(target_arch = "wasm32")]
pub mod browser;
/// Direct local-CUPS transport, independent of command-line spooler selection.
#[cfg(not(target_arch = "wasm32"))]
pub mod cups;
/// Sheets drawn by the application, sent through GDI (Windows).
mod drawn;
#[cfg(any(test, windows))]
mod font_names;
#[cfg(any(test, windows))]
mod grayscale;
#[cfg(any(test, windows))]
mod image_tiles;
#[cfg(any(windows, all(test, not(target_arch = "wasm32"))))]
mod lookups;
#[cfg(any(target_os = "macos", test))]
mod mac_custom_papers;
/// Plan the two passes of manual two-sided printing and handle spooler replies.
pub mod manual_duplex;
pub mod postscript;
mod ppd_names;
/// Print as image: the pixel grid a printed region is drawn on.
pub mod raster;
pub mod spool;
pub mod submission;
pub use drawn::{DrawnSheet, MAX_DRAWN_PAGES, SheetPainter, draw_refused, submit_drawn};

pub(crate) mod dev_mode;
#[cfg(any(test, windows))]
pub(crate) mod progress;
// Windows evens out the sheets' paper shape; CUPS reads which way they run (`turns_landscape`).
#[cfg(any(test, not(target_arch = "wasm32")))]
pub(crate) mod sheets;
#[cfg(test)]
pub(crate) mod spool_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(any(test, windows))]
pub(crate) mod ticket;
#[cfg(windows)]
pub(crate) mod windows;
mod windows_paper;
#[cfg(any(test, windows))]
pub(crate) mod windows_route;
#[cfg(any(test, windows))]
pub(crate) mod xml;

pub use windows_paper::{
    WindowsPaper, WindowsPaperCatalog, WindowsPaperSize, margins_from_imageable_mm, windows_form_for_settings, windows_paper_catalog,
    windows_paper_sizes,
};

/// Native Windows driver settings, printable geometry and explicit RGB/GDI transport.
/// Callers perform ICC conversion and compose page pixels/vector strokes. Other platforms
/// return `rgb::PrintError::Unsupported`; the PDF spooler remains independent of this API.
pub mod rgb {
    pub use craft_winprint_gdi::*;
}

/// Printer selection and job settings for egui (`ui` feature).
#[cfg(feature = "ui")]
pub mod ui;

/// The registrations of this crate's UI types, for its integration binary.
#[cfg(feature = "screen-testing")]
pub mod testing {

    #[cfg(feature = "suite")]
    craft_ui::registry!();
}

/// A system spooler failure. Document permissions belong to the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The spooler failed or refused; the text is its message.
    Spool(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spool(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for Error {}

/// A printer the system knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Printer {
    /// The destination `lp -d` and the spooler know the printer by.
    pub name: String,
    /// The printer's human name (CUPS `printer-info`), empty when the spooler gives none. A CUPS
    /// queue name can't hold dots or spaces, so a printer added as `192.0.2.15` is the queue
    /// `_192_0_2_15` described as `192.0.2.15`. Windows names are already human: empty there.
    pub description: String,
    /// Whether this is the system default printer.
    pub default: bool,
    /// Whether the Windows driver reports duplex support; None when unknown (CUPS).
    pub two_sided: Option<bool>,
}

/// A paper size a printer's driver offers, as the driver names it, with its sides in points.
#[derive(Clone, Debug, PartialEq)]
pub struct PrinterPaper {
    /// The driver's display name, else the standard name of the size, else its size in points.
    pub name: String,
    /// The width the driver lists, in points.
    /// Uses the standard width when the driver gives only one side of a standard paper.
    pub width: f64,
    /// The height the driver lists, in points.
    /// Uses the standard height when the driver gives only one side of a standard paper.
    pub height: f64,
}

/// The user's macOS Manage Custom Sizes entries, with dimensions in points. Missing, malformed
/// or oversized preferences add nothing. This reads only the preferences file; it neither changes
/// printer settings nor queries a device. Other platforms return no entries.
/// At most 400 distinct name/size entries are returned, sorted by name, with names capped at
/// 128 characters and positive, finite sides no greater than 200 inches (14,400 points).
pub fn mac_custom_papers() -> Vec<PrinterPaper> {
    #[cfg(target_os = "macos")]
    {
        let Some(folder) = std::env::var_os("HOME") else { return Vec::new() };
        let path = std::path::PathBuf::from(folder).join("Library/Preferences/com.apple.print.custompapers.plist");
        mac_custom_papers::read(&path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// One paper offered by a Windows queue, with an identity when the driver has a distinct named option.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowsPaperChoice {
    /// The paper's name and size as the driver lists them; the standard size for a standard paper
    /// the driver gives only one side of.
    pub paper: PrinterPaper,
    /// `None` for an unnamed or ambiguous driver option, and for a standard paper the driver gives
    /// only one side of: it can only be used by physical size.
    pub form: Option<WindowsPaperForm>,
}

/// A named `PageMediaSize` option from one Windows queue's PrintCapabilities.
/// Use it only with that queue. Refresh the catalog after a driver or form change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsPaperForm {
    printer: String,
    namespace: String,
    name: String,
    #[cfg(windows)]
    display_name: Option<String>,
    #[cfg(windows)]
    size: (u32, u32),
}

impl WindowsPaperForm {
    /// An opaque key for distinguishing options within the selected queue.
    pub fn id(&self) -> String {
        format!("{}:{}{}", self.namespace.len(), self.namespace, self.name)
    }

    /// The queue that offered this form.
    pub fn printer(&self) -> &str {
        &self.printer
    }
}

/// Two-sided printing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Duplex {
    /// One side of each sheet.
    #[default]
    Off,
    /// Both sides, flipping on the long edge (books, portrait pages).
    LongEdge,
    /// Both sides, flipping on the short edge (calendars, landscape pages).
    ShortEdge,
}

/// How sheets are fitted to the paper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Scaling {
    /// Preserve the PDF's physical sheet size, even when hardware margins clip it.
    #[default]
    Exact,
    /// Use matching driver paper or its default and shrink oversized sheets to fit.
    /// Smaller sheets retain their size; the printable area centers the result.
    /// On Windows every sheet of the job goes on that one paper.
    ShrinkToFit,
}

/// An explicit colour choice for one job. Leave it unset to keep the queue or driver choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputColor {
    /// Ask the driver to print in colour.
    Color,
    /// Ask the driver to print in monochrome.
    Monochrome,
}

/// How a Windows job reaches the printer's driver. The route is chosen before anything is sent,
/// and a submission that fails on one route is not sent again on the other. An application that
/// draws its own sheets can then call [`draw_refused`], which prints a job that was never sent as
/// vectors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum WindowsRoute {
    /// `Windows.Data.Pdf` draws each page with Direct2D into the XPS print API, as vectors.
    #[default]
    Xps,
    /// Each page is drawn as a bitmap on a GDI printer DC, at most 300 dpi, and the job is
    /// followed in the spooler until it reports the job printed or sent to the printer whole. The
    /// route is for a printer whose driver does not
    /// render XPS itself ([`xps_driver`] is `Some(false)`) and refuses jobs on the XPS route. A
    /// job for a driver that renders XPS, or whose driver type can't be read, is refused before
    /// anything is sent. The output is raster: text and vector art reach the printer as pixels, so
    /// the route does not suit cutters, engravers or plotters, which follow vector paths.
    GdiRaster,
}

/// The settings of one print job.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    /// `None` = the system default printer.
    pub printer: Option<String>,
    /// Number of copies; clamped to 1..=999 when sent.
    pub copies: u32,
    /// Whether copies of a multi-page document come out as complete sets.
    pub collate: bool,
    /// `None` preserves the printer's duplex default; `Some(Off)` forces simplex.
    pub duplex: Option<Duplex>,
    /// How sheets are fitted to the paper.
    pub scaling: Scaling,
    /// Whether to print in monochrome.
    pub grayscale: bool,
    /// The caller has already made the pages grey (storytold/pdfcraft#5806): `grayscale` is then
    /// asked of the driver where it has a grey option, but a driver that has none, or doesn't keep
    /// it, still prints the job instead of refusing it. Off, a driver that drops `grayscale` is
    /// refused, since the pages would come out in colour. Windows only; CUPS never refuses.
    pub grey_pages: bool,
    /// The job's name in the print queue.
    pub title: String,
    /// The printer driver's own job options (a PPD keyword and the chosen value), such as the
    /// paper tray or paper type; see [`printer_options`]. CUPS only except for the shared colour
    /// setting, which is also read by the Windows driver path. See [`Job::set_output_color`].
    pub options: Vec<(String, String)>,
    /// The settings chosen in the Windows printer driver's own dialog ([`driver_settings_dialog`]),
    /// for this job only: media type, print quality and the driver's other options. The job's
    /// own copies, collation, paper, orientation and scaling win over them, and so do `duplex`
    /// when it is set and the job's explicit colour setting; the dialog's pages per sheet, binding and
    /// poster features are removed from them. A job printed on a printer of another name than the
    /// one they were chosen for prints without them. Windows only; CUPS ignores them.
    pub driver_settings: Option<DriverSettings>,
    /// How the job reaches the driver ([`WindowsRoute`]). Windows only; CUPS ignores it.
    pub windows_route: WindowsRoute,
}

/// The settings a Windows printer driver's own dialog returned for one printer
/// ([`driver_settings_dialog`]): its DEVMODE, private part included.
#[derive(Clone, PartialEq, Eq)]
pub struct DriverSettings {
    printer: String,
    dev_mode: rgb::DevMode,
}

impl Job {
    /// Set a job's colour request without changing its driver settings or paper options.
    pub fn set_output_color(&mut self, choice: Option<OutputColor>) {
        self.options.retain(|(key, _)| !key.eq_ignore_ascii_case("print-color-mode"));
        self.grayscale = choice == Some(OutputColor::Monochrome);
        if choice == Some(OutputColor::Color) {
            self.options.push(("print-color-mode".to_owned(), "color".to_owned()));
        }
    }

    /// The job's explicit colour request. The existing `grayscale` flag remains authoritative.
    pub fn output_color(&self) -> Option<OutputColor> {
        if self.grayscale {
            return Some(OutputColor::Monochrome);
        }
        self.options
            .iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case("print-color-mode"))
            .filter(|(_, value)| value.eq_ignore_ascii_case("color"))
            .map(|_| OutputColor::Color)
    }
}

// Vendor settings can contain a Secure Print PIN. A job diagnostic may identify
// the printer, but must never format the opaque bytes returned by its driver.
impl std::fmt::Debug for DriverSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriverSettings").field("printer", &self.printer).finish_non_exhaustive()
    }
}

impl DriverSettings {
    /// Settings for `printer`, for example ones an app kept from an earlier
    /// [`driver_settings_dialog`] (`rgb::DevMode::to_hex` and `from_hex`).
    pub fn new(printer: impl Into<String>, dev_mode: rgb::DevMode) -> Self {
        Self { printer: printer.into(), dev_mode }
    }

    /// The printer the settings were chosen for.
    pub fn printer(&self) -> &str {
        &self.printer
    }

    /// The driver's DEVMODE, as its dialog returned it.
    pub fn dev_mode(&self) -> &rgb::DevMode {
        &self.dev_mode
    }

    /// The colour and two-sided choices these settings hold, so an app can show them in its own
    /// controls (its Grayscale box and two-sided choice), also for settings it kept from an
    /// earlier dialog.
    pub fn choices(&self) -> DriverChoices {
        DriverChoices { grayscale: dev_mode::grey(&self.dev_mode), duplex: dev_mode::duplex(&self.dev_mode) }
    }
}

/// What the user chose in the driver's own dialog for options a job also sets itself
/// ([`driver_settings_dialog_choices`], [`DriverSettings::choices`]). An app shows them in its
/// own controls, so the job asks for what the dialog shows: while [`Job::grayscale`] is on, the
/// job prints grey whatever colour the dialog's settings hold, and a `Some` [`Job::duplex`] wins
/// over the dialog's two-sided setting. `None`: the dialog's settings leave that option to the
/// driver's others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DriverChoices {
    /// `Some(true)`: grey (monochrome); `Some(false)`: colour.
    pub grayscale: Option<bool>,
    /// The two-sided setting.
    pub duplex: Option<Duplex>,
}

/// The paper and orientation the user changed in the driver's own dialog
/// ([`driver_settings_dialog_sheet`]), for the app to show in its own paper controls: the job
/// prints on the paper the app asks for, whatever the dialog shows. `None`: the dialog returned
/// what it opened on, or the driver does not say. A paper that the settings give only by its form
/// name, with no number and no sides, is not reported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DriverSheet {
    /// The width and height of the upright paper in micrometers, as the driver states them.
    pub size: Option<(u32, u32)>,
    /// Whether [`size`](Self::size) is a custom paper's: the settings give a side or both, under no
    /// number, the custom number or a number that the driver lists without a size. A custom sheet can
    /// be a tenth of a millimeter off a standard paper; the size of a numbered paper can be off by
    /// that much because the driver rounded it. `false` without a size.
    pub custom: bool,
    /// `Some(true)`: turned to landscape; `Some(false)`: turned back upright.
    pub landscape: Option<bool>,
}

/// The job's [`Job::driver_settings`] when they were chosen for the printer named exactly
/// `printer`. Settings chosen for a printer of another name are left out, since Windows may
/// replace settings meant for another printer with defaults.
pub(crate) fn settings_for<'a>(job: &'a Job, printer: &str) -> Option<&'a DriverSettings> {
    job.driver_settings.as_ref().filter(|settings| settings.printer() == printer)
}

impl Default for Job {
    fn default() -> Self {
        Job {
            printer: None,
            copies: 1,
            collate: true,
            duplex: None,
            scaling: Scaling::Exact,
            grayscale: false,
            grey_pages: false,
            title: "Craft".into(),
            options: Vec::new(),
            driver_settings: None,
            windows_route: WindowsRoute::Xps,
        }
    }
}

/// The `lpstat -d` line's destination name, when the spooler has a default.
fn default_destination(out: &str) -> Option<&str> {
    out.lines().find_map(|l| l.strip_prefix("system default destination:")).map(str::trim)
}

/// The longest description kept, in characters: a dialog shows a name, not a paragraph.
const MAX_DESCRIPTION: usize = 256;

/// Parse `lpstat -p -d` output, or `lpstat -l -p -d`, whose indented `Description:` line under a
/// queue becomes its [`Printer::description`].
pub fn parse_lpstat(out: &str) -> Vec<Printer> {
    let default = default_destination(out);
    let mut printers: Vec<Printer> = Vec::new();
    // Whether the last queue has had its Description line, even an empty one.
    let mut described = false;
    for line in out.lines() {
        if let Some(name) = line.strip_prefix("printer ").and_then(|l| l.split_whitespace().next()) {
            printers.push(Printer { name: name.to_string(), description: String::new(), default: default == Some(name), two_sided: None });
            described = false;
        } else if line.starts_with(char::is_whitespace) && !described {
            // Only a queue's own detail lines are indented; the first description wins.
            let Some(description) = line.trim_start().strip_prefix("Description:") else { continue };
            if let Some(printer) = printers.last_mut() {
                printer.description = description.trim().chars().take(MAX_DESCRIPTION).collect();
                described = true;
            }
        }
    }
    printers
}

/// Parse `lpstat -e` output: destination names, one per line.
pub fn parse_lpstat_e(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

/// The paper tray's PPD keyword.
const TRAY: &str = "InputSlot";

/// Apple's CUPS option for the macOS Print dialog's Paper Feed. Sent empty (Auto Select), it
/// drops the PPD's default tray from a job that names none, so the printer feeds from a tray
/// holding the job's paper.
const APPLE_TRAY: &str = "AP_D_InputSlot";

/// The paper tray choice that names no tray: the printer picks one holding the job's paper
/// (macOS: Auto Select). It is empty, which is not a PPD keyword, so [`lp_args`] never sends it
/// as an `InputSlot`. See [`apply_queue_defaults`].
pub const AUTO_SELECT: &str = "";

/// The `lp` arguments for a job. There is no file argument: `lp` reads the job from stdin.
///
/// On macOS a job that names no paper tray asks for Auto Select (`AP_D_InputSlot=`), as the
/// system Print dialog does. Without it CUPS takes the tray from the PPD's default, and a printer
/// whose default tray is empty or holds other paper keeps the job waiting while CUPS reports it
/// completed (storytold/pdfcraft#3752). A tray the job does name wins: given both, CUPS uses the
/// `InputSlot`.
pub fn lp_args(job: &Job) -> Vec<String> {
    lp_args_for(job, cfg!(target_os = "macos"))
}

/// [`lp_args`] for Apple's CUPS or another, so tests cover both on any platform.
fn lp_args_for(job: &Job, apple: bool) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(p) = &job.printer {
        a.extend(["-d".to_string(), p.clone()]);
    }
    a.extend(["-n".to_string(), job.copies.clamp(1, 999).to_string()]);
    a.extend(["-t".to_string(), job.title.clone()]);
    let mut opt = |o: &str| a.extend(["-o".to_string(), o.to_string()]);
    opt(if job.collate { "collate=true" } else { "collate=false" });
    if let Some(duplex) = job.duplex {
        opt(match duplex {
            Duplex::Off => "sides=one-sided",
            Duplex::LongEdge => "sides=two-sided-long-edge",
            Duplex::ShortEdge => "sides=two-sided-short-edge",
        });
    }
    if job.grayscale {
        opt("print-color-mode=monochrome");
    }
    match job.scaling {
        // `fit-to-page` is the older CUPS option and does not override the IPP `print-scaling`
        // job attribute, so a queue defaulting to `auto` (IPP Everywhere's default) would still
        // shrink a paper-sized sheet into the printable area: A4 with 3 mm margins prints at
        // 97 % (storytold/pdfcraft#7207). `none` keeps the sheet at its size; hardware margins clip it.
        Scaling::Exact => {
            opt("fit-to-page=false");
            opt("print-scaling=none");
        }
        // PWG 5100.13 §6.2.5: auto-fit fits oversized pages and leaves smaller pages unscaled.
        Scaling::ShrinkToFit => opt("print-scaling=auto-fit"),
    }
    let mut tray_named = false;
    for (key, value) in &job.options {
        // CUPS uses the last occurrence. Keep saved driver options from overriding the job's Grayscale setting.
        if job.grayscale && key.eq_ignore_ascii_case("print-color-mode") {
            continue;
        }
        // Driver options are PPD keywords; anything else is not something lp can be given.
        if is_ppd_keyword(key) && is_ppd_keyword(value) && !handles_option(key) {
            // CUPS matches option names without regard to case.
            tray_named |= key.eq_ignore_ascii_case(TRAY) || key.eq_ignore_ascii_case(APPLE_TRAY);
            a.extend(["-o".to_string(), format!("{key}={value}")]);
        }
    }
    if apple && !tray_named {
        a.extend(["-o".to_string(), format!("{APPLE_TRAY}=")]);
    }
    a
}

/// [`lp_args_for`] for the print-ready `pdf` it sends: with `orientation-requested=4` when
/// [`turns_landscape`] says so on Apple's CUPS, and with the sheet's paper as well on other CUPS
/// builds ([`landscape_media`]).
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn lp_args_with_pdf(job: &Job, pdf: &[u8], apple: bool) -> Vec<String> {
    let mut a = lp_args_for(job, apple);
    let media = if apple { None } else { landscape_media(pdf, job) };
    if media.is_some() || turns_landscape(pdf, job, apple) {
        a.extend(media.into_iter().flat_map(|media| ["-o".to_string(), format!("media={media}")]));
        a.extend(["-o".to_string(), "orientation-requested=4".to_string()]);
    }
    a
}

/// The paper that turns a job's landscape sheets on CUPS builds other than Apple's, as a PWG
/// 5101.1 name of the upright sheet. With `print-scaling=none`, cups-filters leaves a landscape
/// sheet unturned and cut off unless the job names both its paper and its orientation; either
/// alone changes nothing. CUPS matches the name to the queue's own paper by its size, either way
/// round, so stock the driver lists wide (labels) still prints as listed.
///
/// `None` unless every sheet is landscape and of one size; when the job names its own paper; and
/// for shrink-to-fit, where the filter turns the sheet itself and fits it to the queue's paper.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
fn landscape_media(pdf: &[u8], job: &Job) -> Option<String> {
    if job.scaling != Scaling::Exact || job.options.iter().any(|(key, _)| key.eq_ignore_ascii_case("media")) {
        return None;
    }
    let sizes = landscape_sheets(pdf, job)?;
    let (long, short) = *sizes.first()?;
    if sizes.iter().any(|(w, h)| (w - long).abs() > sheets::SAME || (h - short).abs() > sheets::SAME) {
        return None;
    }
    let mm = |points: f64| (points * 2540.0 / 72.0).round() / 100.0;
    let size = format!("{}x{}mm", mm(short), mm(long));
    Some(format!("custom_{size}_{size}"))
}

/// Whether a job asks Apple's CUPS to turn its sheets a quarter turn onto the paper
/// (`orientation-requested` 4, landscape): when every sheet of the print-ready PDF is wider than
/// it is tall. A job's paper is named portrait (`Letter`), and Apple's PDF filter puts a sheet on
/// it as the sheet's own box runs, so without this a landscape sheet prints unturned on portrait
/// paper with its far side cut off (storytold/photocraft#7860, storytold/pdfcraft#2713).
///
/// The option is the whole job's, so a job that mixes orientations gets none. Apple's filter
/// places a sheet by its visible box (the CropBox) and ignores `/Rotate`; a job with a
/// quarter-turned sheet is left as it was rather than judged either way. So is a job whose
/// `options` already name an orientation (a driver choice, or the caller's own; CUPS reads option
/// names without regard to case), and a PDF that can't be read. Other CUPS builds need the paper
/// named too: [`landscape_media`].
#[cfg(any(test, not(target_arch = "wasm32")))]
pub(crate) fn turns_landscape(pdf: &[u8], job: &Job, apple: bool) -> bool {
    apple && landscape_sheets(pdf, job).is_some()
}

/// The width and height of each sheet, in points, when every one is landscape and the job's
/// options name no orientation.
#[cfg(any(test, not(target_arch = "wasm32")))]
fn landscape_sheets(pdf: &[u8], job: &Job) -> Option<Vec<(f64, f64)>> {
    let named = |key: &str| key.eq_ignore_ascii_case("orientation-requested") || key.eq_ignore_ascii_case("landscape");
    if job.options.iter().any(|(key, _)| named(key)) {
        return None;
    }
    let read = sheets::read(pdf).ok()?;
    read.sheets
        .iter()
        .map(|sheet| {
            let (width, height) = sheet.size();
            (sheet.rotate % 180 == 0 && width > height + sheets::SAME).then_some((width, height))
        })
        .collect()
}

/// One of the printer driver's job options (a PPD `OpenUI` or `JCLOpenUI` entry), such as the paper tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrinterOption {
    /// The PPD keyword (`InputSlot`).
    pub key: String,
    /// What the driver calls it (`Paper tray`); the keyword when it gives no name.
    pub label: String,
    /// The driver's group (`Paper Handling`); empty outside a group and for an option
    /// listed by `lpoptions`, which names no groups.
    pub group: String,
    /// The choices: keyword and label (`Tray2`, `Tray 2`).
    pub choices: Vec<(String, String)>,
    /// The choice the printer uses when a job doesn't say. For options listed by the `lpoptions`
    /// fallback, this is empty when a custom value is starred. For PPD-supplied options, the PPD
    /// default is retained when the current value is not among the choices. It is also empty for
    /// the macOS tray's [`AUTO_SELECT`] (see [`apply_queue_defaults`]).
    pub default: String,
}

/// Options Craft's Print dialog sets itself (paper, two-sided, collation), so the driver's
/// copies of them are neither shown nor sent.
pub const HANDLED_OPTIONS: &[&str] =
    &["PageSize", "PageRegion", "Duplex", "Collate", "ImageableArea", "PaperDimension", "fit-to-page", "print-scaling"];

fn handles_option(key: &str) -> bool {
    HANDLED_OPTIONS.iter().any(|option| option.eq_ignore_ascii_case(key))
}

/// Caps on what a PPD may make the dialog hold (PPDs are text files from the printer vendor).
const MAX_OPTIONS: usize = 400;
const MAX_CHOICES: usize = 400;
/// Longest group, option or choice label kept, in characters; every option copies its group's.
const MAX_PPD_LABEL: usize = 256;

/// `label`, cut to [`MAX_PPD_LABEL`] characters.
fn ppd_label(label: &str) -> String {
    label.chars().take(MAX_PPD_LABEL).collect()
}

/// A PPD keyword: printable ASCII without spaces, `/`, `:` or `=`.
fn is_ppd_keyword(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'/' | b':' | b'=' | b'"'))
}

/// `Name/Label` → (`Name`, `Label`), the label falling back to the name.
fn name_label(s: &str) -> (&str, &str) {
    match s.split_once('/') {
        Some((n, l)) if !l.trim().is_empty() => (n.trim(), l.trim()),
        Some((n, _)) => (n.trim(), n.trim()),
        None => (s.trim(), s.trim()),
    }
}

/// The job options a PPD offers, in file order, without the installable-hardware group and the
/// options Craft sets itself ([`HANDLED_OPTIONS`]). An option the driver sends as printer commands
/// (`*JCLOpenUI`) is one like any other. Lenient: malformed lines are skipped.
pub fn parse_ppd(ppd: &str) -> Vec<PrinterOption> {
    let mut out: Vec<PrinterOption> = Vec::new();
    let names = ppd_names::Encoding::of(ppd);
    let (mut group, mut group_key) = (String::new(), String::new());
    let mut open: Option<PrinterOption> = None;
    for line in ppd.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("*OpenGroup:") {
            let (k, l) = name_label(rest);
            (group_key, group) = (k.to_string(), ppd_label(&names.read(k, l)));
        } else if line.starts_with("*CloseGroup") {
            (group_key, group) = (String::new(), String::new());
        } else if let Some(rest) = line.strip_prefix("*OpenUI").or_else(|| line.strip_prefix("*JCLOpenUI")) {
            let Some((head, _kind)) = rest.trim().rsplit_once(':') else { continue };
            let (key, label) = name_label(head.trim().trim_start_matches('*'));
            open = is_ppd_keyword(key).then(|| PrinterOption {
                key: key.to_string(),
                label: ppd_label(&names.read(key, label)),
                group: group.clone(),
                choices: Vec::new(),
                default: String::new(),
            });
        } else if line.starts_with("*CloseUI") || line.starts_with("*JCLCloseUI") {
            if let Some(o) = open.take()
                && !o.choices.is_empty()
                && group_key != "InstallableOptions"
                && !handles_option(&o.key)
                && out.len() < MAX_OPTIONS
            {
                out.push(o);
            }
        } else if let Some(o) = open.as_mut() {
            let Some(rest) = line.strip_prefix('*') else { continue };
            if let Some(value) = rest.strip_prefix("Default").and_then(|r| r.strip_prefix(o.key.as_str())).and_then(|r| r.strip_prefix(':')) {
                o.default = value.trim().to_string();
            } else if let Some(rest) = rest.strip_prefix(o.key.as_str()).and_then(|r| r.strip_prefix([' ', '\t'])) {
                // `*InputSlot Tray2/Tray 2: "<< ... >>"`; the code after the colon is the driver's.
                let head = rest.split_once(':').map_or(rest, |(h, _)| h);
                let (choice, label) = name_label(head);
                if is_ppd_keyword(choice) && o.choices.len() < MAX_CHOICES && o.choices.iter().all(|(c, _)| c != choice) {
                    o.choices.push((choice.to_string(), ppd_label(&names.read(choice, label))));
                }
            }
        }
    }
    for o in &mut out {
        if !o.choices.iter().any(|(c, _)| *c == o.default) {
            o.default = o.choices.first().map(|(c, _)| c.clone()).unwrap_or_default();
        }
    }
    out
}

/// The current choice of each option in `lpoptions -p NAME -l` output (`Key/Label: a *b c`): the
/// queue's defaults, including the user's own (`~/.cups/lpoptions`).
pub fn parse_lpoptions(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| {
            let (head, choices) = l.rsplit_once(':')?;
            let (key, _) = name_label(head);
            let current = choices.split_whitespace().find_map(|c| c.strip_prefix('*'))?;
            Some((key.to_string(), current.to_string()))
        })
        .collect()
}

/// Make each option's default the queue's current choice (`current`, from [`parse_lpoptions`]:
/// the queue's defaults with the user's own), skipping choices the driver doesn't offer.
///
/// On macOS the paper tray then starts with [`AUTO_SELECT`], as its default, which is what
/// [`lp_args`] sends for a job that names no tray. That is left out when the user's own defaults
/// name a different tray than the driver's default: `lp` adds that tray to every job, and it wins
/// over Auto Select. A user default naming the driver's own default tray can't be told apart from
/// no user default, so it shows as Auto Select although the job still goes to that tray.
pub fn apply_queue_defaults(options: &mut [PrinterOption], current: &[(String, String)]) {
    apply_queue_defaults_for(options, current, cfg!(target_os = "macos"));
}

/// [`apply_queue_defaults`] for Apple's CUPS or another, so tests cover both on any platform.
fn apply_queue_defaults_for(options: &mut [PrinterOption], current: &[(String, String)], apple: bool) {
    // CUPS matches option and choice names without regard to case; the PPD's spelling is kept.
    let driver_tray = options.iter().find(|o| o.key.eq_ignore_ascii_case(TRAY)).map(|o| o.default.clone());
    for (key, value) in current {
        if let Some(o) = options.iter_mut().find(|o| o.key.eq_ignore_ascii_case(key))
            && let Some(choice) = o.choices.iter().find(|(c, _)| c.eq_ignore_ascii_case(value)).map(|(c, _)| c.clone())
        {
            o.default = choice;
        }
    }
    if apple
        && let Some(tray) = options.iter_mut().find(|o| o.key.eq_ignore_ascii_case(TRAY))
        && driver_tray.as_ref() == Some(&tray.default)
    {
        tray.choices.insert(0, (AUTO_SELECT.to_string(), "Auto Select".to_string()));
        tray.default = AUTO_SELECT.to_string();
    }
}

/// A PPD's text: UTF-8. When it isn't valid UTF-8, it is Windows ANSI if its `*LanguageEncoding`
/// says so, and ISO Latin-1 (the PPD default) otherwise.
pub fn ppd_text(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }
    let text: String = bytes.iter().map(|&b| char::from(b)).collect();
    match ppd_names::Encoding::of(&text) {
        ppd_names::Encoding::WindowsAnsi => bytes.iter().map(|&b| craft_codepage::cp1252(b)).collect(),
        _ => text,
    }
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn local_ppd(printer: &str) -> Option<String> {
    use std::io::Read as _;
    if !is_ppd_keyword(printer) {
        return None;
    }
    const PPD_CAP: u64 = 16 << 20;
    let mut bytes = Vec::new();
    std::fs::File::open(format!("/etc/cups/ppd/{printer}.ppd")).ok()?.take(PPD_CAP).read_to_end(&mut bytes).ok()?;
    Some(ppd_text(&bytes))
}

/// The driver's job options for a CUPS queue or saved instance, without the ones Craft sets itself
/// ([`HANDLED_OPTIONS`]). They come from the queue's local PPD or, when that gives none
/// of them (a remote server's queue, a sandbox that hides `/etc`), from `lpoptions -p NAME -l`, which
/// lists the choices too. Empty when neither gives any or on other platforms. Reads files and runs
/// `lpoptions`, so call it when the user asks, not every frame.
pub fn printer_options(printer: &str) -> Vec<PrinterOption> {
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let Some(queue) = cups::media::catalog_queue(printer) else { return Vec::new() };
        let ppd = cups::media::selected_scheduler().filter(cups::media::system_ppd_directory).and_then(|_| local_ppd(queue));
        let mut command = std::process::Command::new("lpoptions");
        command.args(["-p", printer, "-l"]);
        let listing = output_within_status(&mut command, QUEUES_LIMIT, &Clock::REAL)
            .ok()
            .filter(|(_, status)| status.success())
            .map(|(bytes, _)| bytes)
            .unwrap_or_default();
        cups::options::driver_options(ppd.as_deref(), &String::from_utf8_lossy(&listing))
    }
    #[cfg(not(all(unix, not(target_arch = "wasm32"))))]
    {
        let _ = printer;
        Vec::new()
    }
}

/// Whether [`open_printer_preferences`] can show the driver's own settings window (Windows).
pub const HAS_PRINTER_PREFERENCES: bool = cfg!(windows);

/// Open the printer driver's Printing Preferences window (Windows: `printui.dll`). What the user
/// sets there is saved as that printer's defaults for this Windows user, which every job starts
/// from; the Print dialog's copies, two-sided, grayscale and paper still apply on top.
pub fn open_printer_preferences(printer: &str) -> Result<(), Error> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // printui takes the name in quotes; Windows printer names can't contain one anyway.
        if printer.is_empty() || printer.contains('"') {
            return Err(Error::Spool("not a printer name".into()));
        }
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let rundll = std::path::Path::new(&root).join("System32").join("rundll32.exe");
        std::process::Command::new(rundll)
            .raw_arg("printui.dll,PrintUIEntry")
            .raw_arg("/e")
            .raw_arg("/n")
            .raw_arg(format!("\"{printer}\""))
            .spawn()
            .map(|_| ())
            .map_err(|e| Error::Spool(format!("the printer's preferences could not be opened: {e}")))
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        Err(Error::Spool("printer preferences open only on Windows; use the printer's options instead".into()))
    }
}

/// Whether [`driver_settings_dialog`] can show the driver's own dialog for one job (Windows).
pub const HAS_DRIVER_SETTINGS_DIALOG: bool = cfg!(windows);

/// Show the job printer's driver dialog (Windows: `DocumentProperties`), modal to `parent` (a
/// window handle), for this job only. The dialog opens on the job's [`Job::driver_settings`] when
/// they were chosen for this printer and the driver still reads them, without what the job
/// decides itself (see [`Job::driver_settings`]), else on the settings the driver gives a new
/// job, with the job's copies and collation, and grey when [`Job::grayscale`] is on. `Ok(true)`:
/// the user chose OK and `job.driver_settings` holds the new settings. `Ok(false)`: the user
/// canceled, or the dialog returned the settings it opened on unchanged (some drivers return OK
/// from Cancel), and the job is unchanged. The settings are kept in the job only; unlike
/// [`open_printer_preferences`], craft-print does not save them as the printer's defaults.
/// [`driver_settings_dialog_choices`] also returns the colour and two-sided choices made in it.
///
/// The paper, orientation and scaling the job's ticket sets are its own, whatever the dialog
/// shows; [`driver_settings_dialog_sheet`] returns the paper and orientation chosen in it. An error says which step failed: the printer, reading the driver's settings, or the
/// dialog itself (a driver without one). Other platforms return an error.
pub fn driver_settings_dialog(job: &mut Job, parent: Option<isize>) -> Result<bool, Error> {
    driver_settings_dialog_choices(job, parent).map(|chosen| chosen.is_some())
}

/// [`driver_settings_dialog`], returning the colour and two-sided choices of the new settings
/// (`Some`, when the user chose OK and the job's settings changed) for the app to show in its own
/// Grayscale and two-sided controls; `None` when the job is unchanged.
pub fn driver_settings_dialog_choices(job: &mut Job, parent: Option<isize>) -> Result<Option<DriverChoices>, Error> {
    #[cfg(windows)]
    {
        dialog_via(job, windows::default_printer(), windows::settings_seed, |printer, seed| rgb::settings_dialog(printer, Some(seed), parent))
    }
    #[cfg(not(windows))]
    {
        let _ = (job, parent);
        Err(Error::Spool("the printer driver's own settings open only on Windows".into()))
    }
}

/// [`driver_settings_dialog`], returning the paper and orientation the user changed in it (`Some`,
/// when the user chose OK and the job's settings changed) for the app to show in its own paper
/// controls; `None` when the job is unchanged. A paper the user left as the dialog opened on it is
/// not reported, so an app that asks for another paper keeps its own.
pub fn driver_settings_dialog_sheet(job: &mut Job, parent: Option<isize>) -> Result<Option<DriverSheet>, Error> {
    #[cfg(windows)]
    {
        let papers = |printer: &str| {
            rgb::papers(printer).unwrap_or_else(|e| {
                log::warn!("could not list the printer's papers after its settings dialog: {e}");
                Vec::new()
            })
        };
        sheet_via(job, windows::default_printer(), windows::settings_seed, |printer, seed| rgb::settings_dialog(printer, Some(seed), parent), papers)
    }
    #[cfg(not(windows))]
    {
        let _ = (job, parent);
        Err(Error::Spool("the printer driver's own settings open only on Windows".into()))
    }
}

/// [`driver_settings_dialog_sheet`] with the driver supplied, as for [`dialog_via`]; `papers` lists
/// the papers of the printer named.
#[cfg(any(test, windows))]
pub(crate) fn sheet_via(
    job: &mut Job,
    default: Option<String>,
    seed: impl FnOnce(&Job, &str) -> Result<Seed, Error>,
    dialog: impl FnOnce(&str, &rgb::DevMode) -> rgb::Result<Option<rgb::DevMode>>,
    papers: impl FnOnce(&str) -> Vec<rgb::Paper>,
) -> Result<Option<DriverSheet>, Error> {
    let mut opened = None;
    let chosen = dialog_via(job, default, seed, |printer, seed| {
        opened = Some(seed.clone());
        dialog(printer, seed)
    })?;
    let (Some(_), Some(opened), Some(settings)) = (chosen, opened, &job.driver_settings) else { return Ok(None) };
    Ok(Some(dev_mode::changed_sheet(&opened, settings.dev_mode(), || papers(settings.printer()))))
}

/// [`driver_settings_dialog`] with the default printer, the settings the dialog opens on
/// (`seed`) and the dialog supplied, so tests can stand in for the driver. A job's printer is
/// used as it is named, an empty name included, as when the job is printed.
#[cfg(any(test, windows))]
pub(crate) fn dialog_via(
    job: &mut Job,
    default: Option<String>,
    seed: impl FnOnce(&Job, &str) -> Result<Seed, Error>,
    dialog: impl FnOnce(&str, &rgb::DevMode) -> rgb::Result<Option<rgb::DevMode>>,
) -> Result<Option<DriverChoices>, Error> {
    let printer = match &job.printer {
        Some(printer) => printer.clone(),
        None => default.filter(|p| !p.is_empty()).ok_or_else(|| Error::Spool("there is no default printer; choose a printer".into()))?,
    };
    let seed = seed(job, &printer)?;
    match dialog(&printer, &seed.dev_mode) {
        // Some drivers return OK from Cancel with the settings they were given, so settings that
        // come back unchanged leave the job as it is, unless they replace earlier settings the
        // driver can no longer read.
        Ok(Some(dev_mode)) if dev_mode == seed.dev_mode && !seed.replaces_unreadable => Ok(None),
        Ok(Some(dev_mode)) => {
            let settings = DriverSettings::new(printer, dev_mode);
            let chosen = settings.choices();
            job.driver_settings = Some(settings);
            Ok(Some(chosen))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(Error::Spool(format!("the printer driver's settings dialog could not be shown: {e}"))),
    }
}

/// The settings [`driver_settings_dialog`] opens the driver's dialog on.
#[cfg(any(test, windows))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Seed {
    pub dev_mode: rgb::DevMode,
    /// The job has settings for this printer that the driver could not read, so the seed was
    /// made without them.
    pub replaces_unreadable: bool,
}

/// The DEVMODE at the start of `bytes`, `dmSize + dmDriverExtra` long: the buffer
/// `PrintTicket::to_dev_mode` returns is larger than the settings it holds, and
/// `rgb::DevMode::from_bytes` takes only the exact length. `None` when `bytes` is shorter than its
/// sizes say.
#[cfg(any(test, windows))]
pub(crate) fn whole_dev_mode(mut bytes: Vec<u8>) -> Option<Vec<u8>> {
    let word = |at: usize| bytes.get(at..at + 2).map(|w| usize::from(u16::from_le_bytes([w[0], w[1]])));
    let size = word(68)? + word(70)?;
    (size <= bytes.len()).then(|| {
        bytes.truncate(size);
        bytes
    })
}

/// `lpstat`, forced to print untranslated messages so [`parse_lpstat`] and [`parse_lpstat_e`] can
/// read them.
///
/// `LC_ALL`/`LANG=C` is enough on Linux. macOS CUPS ignores them and follows the user's
/// interface language (`AppleLanguages`) unless `SOFTWARE` is set, in which case it uses `LANG`.
fn lpstat_with(args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new("lpstat");
    c.args(args).env("LC_ALL", "C").env("LANG", "C").env("SOFTWARE", "Craft");
    c
}

/// `lpstat -l -p -d`: the spooler's queues with their descriptions, and the default destination.
pub fn lpstat_command() -> std::process::Command {
    lpstat_with(&["-l", "-p", "-d"])
}

/// `lpstat -e`: every destination CUPS can print to, including driverless network printers no
/// permanent queue exists for (a queue is built only when a job needs one). GTK's and macOS's
/// print dialogs list them the same way. CUPS ≥ 1.7 (2013).
///
/// Gated like its only caller, `printers`' unix block: off unix this is dead code, and the
/// Windows clippy gate builds with `-D warnings`.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn lpstat_e_command() -> std::process::Command {
    lpstat_with(&["-e"])
}

/// How long the printer list waits for `lpstat -l -p -d`. It reads the scheduler's own queues, so
/// it answers at once unless `cupsd` itself has stopped answering (storytold/pdfcraft#6761, where
/// macOS's scheduler had stopped serving its local socket and the Print dialog looked for printers
/// forever).
#[cfg(all(unix, not(target_arch = "wasm32")))]
const QUEUES_LIMIT: std::time::Duration = std::time::Duration::from_secs(15);
/// How long the printer list waits for `lpstat -e`, which also browses the network for driverless
/// printers. Past it the list has the queues without them.
#[cfg(all(unix, not(target_arch = "wasm32")))]
const DISCOVERY_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The printers the system knows (empty when there are none or no spooler): its queues, then the
/// driverless destinations CUPS can print to without one. On CUPS neither question may take more
/// than `QUEUES_LIMIT` and `DISCOVERY_LIMIT`: a scheduler that doesn't answer gives an empty
/// list rather than a Print dialog that waits forever.
pub fn printers() -> Vec<Printer> {
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        printers_via(&mut lpstat_command(), QUEUES_LIMIT, &mut lpstat_e_command(), DISCOVERY_LIMIT, &Clock::REAL)
    }
    #[cfg(windows)]
    {
        windows::printers()
    }
    #[cfg(not(any(windows, all(unix, not(target_arch = "wasm32")))))]
    {
        Vec::new()
    }
}

/// [`printers`] with the two `lpstat` commands, their limits and the clock the limits are kept
/// against supplied, so tests can stand in a command that hangs.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn printers_via(
    queues: &mut std::process::Command,
    queues_limit: std::time::Duration,
    available: &mut std::process::Command,
    available_limit: std::time::Duration,
    clock: &Clock<'_>,
) -> Vec<Printer> {
    // Exits 1 with only driverless printers ("No destinations added"); `-e` still finds them, so
    // the exit status isn't checked.
    let queues = match output_within(queues, queues_limit, clock) {
        Ok(out) => String::from_utf8_lossy(&out).into_owned(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A Flatpak needs lpstat/lp bundled plus the CUPS socket and Avahi (see README).
            log::warn!("no printers: lpstat could not run ({e}); install the CUPS client tools");
            return Vec::new();
        }
        Err(e) => {
            log::warn!("no printers: the CUPS scheduler did not list its queues ({e}); is cupsd running and answering?");
            return Vec::new();
        }
    };
    // A spooler without `-e`, or one whose discovery doesn't answer in time, only loses the
    // driverless names.
    let available = match output_within(available, available_limit, clock) {
        Ok(out) => Some(String::from_utf8_lossy(&out).into_owned()),
        Err(e) => {
            log::info!("lpstat -e gave no driverless printers ({e})");
            None
        }
    };
    printers_parsed(&queues, available.as_deref())
}

/// The most of a command's output that is read: far more than any `lpstat` listing.
#[cfg(all(unix, not(target_arch = "wasm32")))]
const OUTPUT_CAP: u64 = 4 << 20;

/// The time [`output_within`] keeps a command's limit against (`now`), and how it waits before
/// it checks on the command again (`pause`).
#[cfg(all(unix, not(target_arch = "wasm32")))]
struct Clock<'a> {
    now: &'a dyn Fn() -> std::time::Instant,
    pause: &'a dyn Fn(),
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
impl Clock<'static> {
    /// The real clock, checking on the command every 10 ms.
    const REAL: Clock<'static> = Clock { now: &std::time::Instant::now, pause: &|| std::thread::sleep(std::time::Duration::from_millis(10)) };
}

/// Run `command` and collect its standard output, giving it `limit` on `clock`: a command still
/// running then is killed and reaped, and the error is `TimedOut`. Standard input and error are
/// not connected. Use `output_within_status` when the result depends on the exit status.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn output_within(command: &mut std::process::Command, limit: std::time::Duration, clock: &Clock<'_>) -> std::io::Result<Vec<u8>> {
    output_within_status(command, limit, clock).map(|(output, _)| output)
}

#[cfg(all(unix, not(target_arch = "wasm32")))]
fn output_within_status(
    command: &mut std::process::Command,
    limit: std::time::Duration,
    clock: &Clock<'_>,
) -> std::io::Result<(Vec<u8>, std::process::ExitStatus)> {
    use std::io::Read as _;
    use std::process::Stdio;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let stop = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    let Some(mut stdout) = child.stdout.take() else {
        stop(&mut child);
        return Err(std::io::Error::other("the command's output could not be read"));
    };
    // Read on a thread of its own, so a full pipe never holds the command while the deadline is
    // kept here. Past the cap the rest is drained and dropped, so the command still finishes.
    // The output comes back over a channel rather than through `join`: a process the command
    // started can keep the pipe open after the command itself has exited or been killed, and the
    // wait for the output must end at the deadline too. Such a reader is left to finish on its
    // own when that process closes the pipe.
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::Builder::new().name("command output".into()).spawn(move || {
        let mut out = Vec::new();
        let read = (&mut stdout).take(OUTPUT_CAP).read_to_end(&mut out);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
        let _ = tx.send(read.map(|_| out));
    });
    if let Err(e) = reader {
        stop(&mut child);
        return Err(e);
    }
    let timed_out = || std::io::Error::new(std::io::ErrorKind::TimedOut, format!("the command did not answer within {limit:?}"));
    let deadline = (clock.now)() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                // A moment's grace, so output written just before an exit at the deadline counts.
                let left = deadline.saturating_duration_since((clock.now)()).max(std::time::Duration::from_millis(100));
                return match rx.recv_timeout(left) {
                    Ok(read) => read.map(|bytes| (bytes, status)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(timed_out()),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Err(std::io::Error::other("the command's output was lost")),
                };
            }
            Ok(None) if (clock.now)() >= deadline => {
                stop(&mut child);
                return Err(timed_out());
            }
            Ok(None) => (clock.pause)(),
            Err(e) => {
                stop(&mut child);
                return Err(e);
            }
        }
    }
}

/// The printers the system knows, without asking their drivers anything: [`printers`] with
/// `two_sided` unknown. On Windows [`printers`] reads each driver's PrintCapabilities, which can
/// wait on the device (a networked printer in power save), so a Print dialog that only needs
/// names lists them from this without that wait. Submission still checks the job's options with
/// the driver. Elsewhere it is [`printers`], whose `two_sided` is already unknown.
pub fn printer_queues() -> Vec<Printer> {
    #[cfg(windows)]
    {
        windows::printer_queues()
    }
    #[cfg(not(windows))]
    {
        printers()
    }
}

/// Whether `printer`'s driver takes two-sided settings, read for that one printer: the answer
/// [`printers`] gives for it, without asking every other driver too. On Windows that is its
/// PrintCapabilities; `None` when they can't be read or no queue has that name. Elsewhere `None`,
/// as [`printers`] reports. It can wait on the device, so a Print dialog listing from
/// [`printer_queues`] asks it for the printer picked, off the UI thread.
pub fn two_sided(printer: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        windows::two_sided_named(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        None
    }
}

/// Whether `printer`'s driver offers colour that a job can ask for, read for that one printer. On
/// Windows, `Some(true)` when its PrintCapabilities' `PageOutputColor` feature has the schema's
/// `Color` option, the one [`Job::set_output_color`] with [`OutputColor::Color`] asks for and a
/// job then requires; `Some(false)` when the driver has no such option (grey only, no colour
/// feature, or only a vendor's own colour option); `None` when they can't be read or no queue has
/// that name. Elsewhere `None`. An app can ask for colour only where it is offered, so a driver
/// without the option still prints with its own colour setting. It can wait on the device, so ask
/// off the UI thread.
pub fn offers_color(printer: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        windows::offers_color_named(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        None
    }
}

/// Whether `printer`'s driver renders XPS itself: on Windows, `Some(true)` for v4 drivers and v3
/// drivers with an XPS rendering filter, `Some(false)` for GDI drivers, which the XPS print API
/// reaches through Windows' XPS-to-GDI conversion. A page with transparency can come out wrong or
/// fail to print there (storytold/pdfcraft#6155, #5838, #5940), so an app may flatten it first.
/// `None` when it can't be read or no queue has that name, and on other systems.
pub fn xps_driver(printer: &str) -> Option<bool> {
    #[cfg(windows)]
    {
        windows::xps_driver_named(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        None
    }
}

/// The papers `printer`'s driver offers, read for that one printer. On Windows they are the
/// `PageMediaSize` options of its PrintCapabilities, listed once each, with sizes under 1 inch or
/// over 200 inches left out; empty when no queue has that name or the driver can't be read. It can
/// wait on the device, so ask off the UI thread. Elsewhere empty: `cups::media_catalog`
/// lists a CUPS queue's papers.
pub fn printer_papers(printer: &str) -> Vec<PrinterPaper> {
    #[cfg(windows)]
    {
        windows::papers_named(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        Vec::new()
    }
}

/// List paper choices for a Windows queue, preserving separately named forms of equal size.
/// Returns an empty list when the queue has no readable catalog or on other platforms.
pub fn windows_paper_choices(printer: &str) -> Vec<WindowsPaperChoice> {
    #[cfg(windows)]
    return windows::paper_choices_named(printer);
    #[cfg(not(windows))]
    {
        let _ = printer;
        Vec::new()
    }
}

/// The Print dialog's printers from lpstat's two answers: the spooler's queues (`-p -d`), then
/// the driverless destinations of `available` (`-e`) that have no queue — CUPS builds a temporary
/// queue when `lp` sends them a job. Each destination once, queues first; the default still comes
/// from `-d`, so a driverless default keeps its marker. `None` when the spooler doesn't know `-e`
/// (CUPS < 1.7, 2013), which loses only the driverless names.
pub fn printers_parsed(queues: &str, available: Option<&str>) -> Vec<Printer> {
    let mut printers = parse_lpstat(queues);
    let default = default_destination(queues);
    if let Some(names) = available {
        let mut seen: std::collections::HashSet<String> = printers.iter().map(|p| p.name.clone()).collect();
        for name in parse_lpstat_e(names) {
            if seen.insert(name.clone()) {
                printers.push(Printer { default: default == Some(name.as_str()), name, description: String::new(), two_sided: None });
            }
        }
    }
    printers
}

/// The Print dialog's printers from the Windows spooler's queues (name, and whether the driver
/// takes two-sided settings when that is known): sorted by name, each once, the default marked
/// when it is one of them.
#[cfg(windows)]
pub(crate) fn printer_list(queues: impl IntoIterator<Item = (String, Option<bool>)>, default: Option<&str>) -> Vec<Printer> {
    let mut queues: Vec<(String, Option<bool>)> = queues.into_iter().filter(|(n, _)| !n.trim().is_empty()).collect();
    queues.sort_by(|a, b| a.0.cmp(&b.0));
    queues.dedup_by(|a, b| a.0 == b.0);
    queues
        .into_iter()
        .map(|(name, two_sided)| Printer { default: default == Some(name.as_str()), name, description: String::new(), two_sided })
        .collect()
}

/// A printer list in the text form craft-print's former PowerShell backend printed: one per line,
/// `*` before the system default, followed by a tab and 2/1 for duplex support. The first `*`
/// wins when a broken spooler marks more than one. [`printers`] no longer uses it; it stays for
/// callers that parse lists in this form.
pub fn parse_windows_printers(out: &str) -> Vec<Printer> {
    let mut printers: Vec<Printer> = out
        .lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.is_empty())
        .map(|l| {
            let (l, two_sided) = match l.rsplit_once('\t') {
                Some((name, "2")) => (name, Some(true)),
                Some((name, "1")) => (name, Some(false)),
                _ => (l, None),
            };
            match l.strip_prefix('*') {
                Some(name) => Printer { name: name.to_string(), description: String::new(), default: true, two_sided },
                None => Printer { name: l.to_string(), description: String::new(), default: false, two_sided },
            }
        })
        .collect();
    let mut seen_default = false;
    for p in &mut printers {
        if p.default {
            p.default = !seen_default;
            seen_default = true;
        }
    }
    printers
}

/// Stops a print job before anything reaches the spooler, from any thread. One token per job:
/// pass it to [`submit_cancellable`] and keep a clone to cancel with.
///
/// On Windows a job first asks the printer's driver for its capabilities, and a networked
/// printer in power save can hold that query for a long time; a driver call can't be
/// interrupted, but a job cancelled meanwhile is never sent when the call returns.
#[derive(Clone, Debug, Default)]
pub struct Cancel(std::sync::Arc<std::sync::atomic::AtomicU8>);

const PENDING: u8 = 0;
const CANCELLED: u8 = 1;
const SENDING: u8 = 2;
#[cfg(any(test, windows, all(unix, not(target_arch = "wasm32"))))]
const CANCELLED_MESSAGE: &str = "the print job was cancelled before anything was sent to the printer";

impl Cancel {
    /// A token for a job that hasn't been cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels the job unless it has started reaching the spooler. `true`: it will never be sent
    /// (its submission returns an error instead). `false`: it was already being sent, which
    /// completes as usual; a job already in the spooler is cancelled from the system's queue.
    pub fn cancel(&self) -> bool {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        match self.0.compare_exchange(PENDING, CANCELLED, AcqRel, Acquire) {
            Ok(_) => true,
            Err(state) => state == CANCELLED,
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Acquire) == CANCELLED
    }

    /// Lets the job be cancelled again after a submission that sent nothing, until the next one
    /// starts sending. A job that was cancelled stays cancelled.
    pub(crate) fn reopen(&self) {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        let _ = self.0.compare_exchange(SENDING, PENDING, AcqRel, Acquire);
    }

    #[cfg(any(test, windows))]
    pub(crate) fn check_cancelled(&self) -> Result<(), Error> {
        if self.is_cancelled() { Err(Error::Spool(CANCELLED_MESSAGE.into())) } else { Ok(()) }
    }

    /// The last point before anything reaches the spooler: the job is being sent from here on,
    /// unless it was cancelled.
    #[cfg(any(test, windows, all(unix, not(target_arch = "wasm32"))))]
    pub(crate) fn start_sending(&self) -> Result<(), Error> {
        use std::sync::atomic::Ordering::{AcqRel, Acquire};
        match self.0.compare_exchange(PENDING, SENDING, AcqRel, Acquire) {
            Ok(_) | Err(SENDING) => Ok(()),
            Err(_) => Err(Error::Spool(CANCELLED_MESSAGE.into())),
        }
    }
}

/// Send a print-ready PDF to the spooler. Returns the spooler's message: CUPS includes a job id;
/// Windows confirms submission only ("spooled 3 sheet(s)").
pub fn submit(pdf: &[u8], job: &Job) -> Result<String, Error> {
    submit_with_progress(pdf, job, &mut |_, _| {})
}

/// Submit using the exact Windows form from the selected queue's current catalog.
/// The driver must validate the same named option before the job is sent.
/// With [`Scaling::Exact`], the PDF must also match the selected form's dimensions.
pub fn submit_to_windows_form(pdf: &[u8], job: &Job, form: &WindowsPaperForm) -> Result<String, Error> {
    submit_to_windows_form_cancellable(pdf, job, form, &mut |_, _| {}, &Cancel::new())
}

/// Submit to a specific Windows form with the progress and cancellation behavior of
/// [`submit_cancellable`]. The complete job, including the accepted Properties settings,
/// is passed to the same ticket validation and queue submission as [`submit_to_windows_form`].
pub fn submit_to_windows_form_cancellable(
    pdf: &[u8],
    job: &Job,
    form: &WindowsPaperForm,
    progress: &mut dyn FnMut(usize, usize),
    cancel: &Cancel,
) -> Result<String, Error> {
    #[cfg(windows)]
    return windows::submit_with_progress(pdf, job, Some(form), progress, cancel)
        .map(|receipt| receipt.message)
        .map_err(|error| Error::Spool(error.to_string()));
    #[cfg(not(windows))]
    {
        let _ = (pdf, job, form, progress, cancel);
        Err(Error::Spool("Windows paper forms are only available on Windows".into()))
    }
}

/// [`submit`] with Windows sheet-processing progress: `(processed, sheets)` before the first
/// sheet and after each sheet is successfully added to the native print job. Counts refer to
/// source PDF sheets, except when craft-print arranges copies on a driver without collation
/// control. In that case the callback counts the pages actually sent, including any blank
/// backs needed between duplex sheets. CUPS reports no progress.
///
/// The callback runs synchronously on the thread calling this function, need not be `Send`,
/// and should return promptly. It is never retained. All sheets processed is not terminal
/// success: only the returned result confirms submission, and a later failure may follow the
/// last progress event. This does not report physical printing; [`submit_cancellable`] can stop
/// the job before it is sent.
pub fn submit_with_progress(pdf: &[u8], job: &Job, progress: &mut dyn FnMut(usize, usize)) -> Result<String, Error> {
    submit_cancellable(pdf, job, progress, &Cancel::new())
}

/// [`submit_with_progress`] that [`Cancel::cancel`] can stop until the job starts reaching the
/// spooler: on Windows once the driver has been asked about the job and the job holds the
/// PrintTicket provider, on macOS and Linux before `lp` starts. A cancelled job returns an error
/// and nothing is sent.
pub fn submit_cancellable(pdf: &[u8], job: &Job, progress: &mut dyn FnMut(usize, usize), cancel: &Cancel) -> Result<String, Error> {
    submit_cancellable_with_receipt(pdf, job, progress, cancel).map(|receipt| receipt.message).map_err(|error| Error::Spool(error.to_string()))
}

// Log where the application receives the terminal result. The isolated Windows helper runs
// before the application logger starts. Its parent records the error returned over IPC.
pub(crate) fn log_job_error(error: &impl std::fmt::Display) {
    log::warn!("Print job failed: {error}");
}

/// Submit a job once, preserving the queue acknowledgement and any native failure status.
/// Progress counts pages processed by the backend. The receipt confirms queue acceptance.
pub fn submit_cancellable_with_receipt(pdf: &[u8], job: &Job, progress: &mut dyn FnMut(usize, usize), cancel: &Cancel) -> submission::Outcome {
    send_to_spooler(pdf, job, progress, cancel).inspect_err(log_job_error)
}

// The shared submission without logging, for nested shared calls and the isolated helper.
pub(crate) fn send_to_spooler(pdf: &[u8], job: &Job, progress: &mut dyn FnMut(usize, usize), cancel: &Cancel) -> submission::Outcome {
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let _ = progress;
        submit_via_with_receipt(std::process::Command::new("lp"), pdf, job, cancel)
    }
    #[cfg(windows)]
    {
        windows::submit_with_progress(pdf, job, None, progress, cancel)
    }
    #[cfg(not(any(windows, all(unix, not(target_arch = "wasm32")))))]
    {
        let _ = (pdf, job, progress, cancel);
        Err(submission::Failure::not_submitted("printing to a printer isn't available on this platform yet; save the print-ready PDF instead"))
    }
}

/// Prepares a job, then closes its cancellation: reading a large PDF takes time, and a job
/// cancelled meanwhile is never sent.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn prepare_then_send<T>(cancel: &Cancel, prepare: impl FnOnce() -> T) -> Result<T, submission::Failure> {
    let prepared = prepare();
    cancel.start_sending().map_err(|e| submission::Failure::not_submitted(e.to_string()))?;
    Ok(prepared)
}

/// [`submit`] with the spooler command given, so tests can stand in for `lp`.
///
/// The job goes to `lp` on stdin, never through a file: a predictable job folder in a shared
/// temp directory lets another local user read printed documents or swap the file before `lp`
/// reads it.
#[cfg(test)]
pub(crate) fn submit_via(lp: std::process::Command, pdf: &[u8], job: &Job, cancel: &Cancel) -> Result<String, Error> {
    submit_via_with_receipt(lp, pdf, job, cancel).map(|receipt| receipt.message).map_err(|error| Error::Spool(error.to_string()))
}

#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn submit_via_with_receipt(mut lp: std::process::Command, pdf: &[u8], job: &Job, cancel: &Cancel) -> submission::Outcome {
    use std::io::Write;
    use std::process::Stdio;
    use submission::{Failure, NativeStatus, Receipt};

    let args = prepare_then_send(cancel, || lp_args_with_pdf(job, pdf, cfg!(target_os = "macos")))?;
    let mut child = lp
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Failure::not_submitted(format!("the print spooler is not available: {e}")))?;
    let stdin = child.stdin.take();
    // Feed the job on its own thread while collecting the output, so neither side can fill a
    // pipe and wait on the other. Dropping `stdin` at the end closes it: the end of the job.
    let fed_and_out = std::thread::scope(|s| {
        let feeder = std::thread::Builder::new().name("print job".into()).spawn_scoped(s, move || match stdin {
            Some(mut stdin) => stdin.write_all(pdf),
            None => Err(std::io::Error::other("no pipe to the spooler")),
        });
        match feeder {
            Ok(feeder) => {
                let out = child.wait_with_output();
                Ok((feeder.join(), out))
            }
            Err(e) => {
                // No thread to feed it: stop `lp` rather than leave it with an empty job.
                let _ = child.kill();
                let _ = child.wait();
                Err(Failure::unknown(format!("the print job could not be sent to the spooler: {e}")))
            }
        }
    });
    let (fed, out) = fed_and_out?;
    let out = out.map_err(|e| Failure::unknown(format!("could not retrieve the print spooler result: {e}")))?;
    let status = NativeStatus::from_exit(out.status);
    let mut receipt = Receipt::cups(job_message(&out.stdout));
    let confirmed = receipt.job_id.is_some().then_some(receipt.clone());
    if !out.status.success() {
        // A nonzero process exit alone cannot show where the print request failed. A request id
        // printed before it failed is still evidence that the queue received the job.
        let error = String::from_utf8_lossy(&out.stderr);
        let message = if error.trim().is_empty() { "the print command failed".to_owned() } else { error.trim().to_owned() };
        return Err(Failure::OutcomeUnknown { message, status, receipt: confirmed });
    }
    match fed {
        Ok(Ok(())) => {
            receipt.status = status;
            Ok(receipt)
        }
        Ok(Err(error)) => {
            Err(Failure::OutcomeUnknown { message: format!("the print job could not be sent to the spooler: {error}"), status, receipt: confirmed })
        }
        Err(_) => Err(Failure::OutcomeUnknown { message: "the print job could not be sent to the spooler".into(), status, receipt: confirmed }),
    }
}

/// `lp`'s reply ("request id is Office-12"), without the "(0 file(s))" CUPS adds when the job came
/// on stdin: it reads as if nothing was sent.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn job_message(stdout: &[u8]) -> String {
    let s = String::from_utf8_lossy(stdout);
    let s = s.trim();
    s.strip_suffix("(0 file(s))").map_or(s, str::trim_end).to_string()
}

/// [`command_preview`] for the Windows backend; `default` is the default printer's name.
fn windows_preview(job: &Job, default: Option<&str>) -> Vec<String> {
    // The driver's dialog decides what the job leaves open, when its settings are for the printer
    // the job prints on and hold that choice; the preview does not ask the driver to read them.
    let target = job.printer.as_deref().or(default);
    let chosen = target.is_some_and(|printer| settings_for(job, printer).is_some());
    let mut preview = vec![
        "xps-print".into(),
        format!("printer={}", job.printer.as_deref().unwrap_or("(default)")),
        format!("copies={}", job.copies.clamp(1, 999)),
        format!("collate={}", job.collate),
        format!(
            "duplex={}",
            match job.duplex {
                None if chosen => "(driver settings or queue default)",
                None => "(queue default)",
                Some(Duplex::Off) => "one-sided",
                Some(Duplex::LongEdge) => "two-sided-long-edge",
                Some(Duplex::ShortEdge) => "two-sided-short-edge",
            }
        ),
        format!(
            "scaling={}",
            match job.scaling {
                Scaling::Exact => "exact",
                Scaling::ShrinkToFit => "shrink-to-fit",
            }
        ),
        format!(
            "color={}",
            match (job.output_color(), chosen) {
                (Some(OutputColor::Monochrome), _) => "monochrome",
                (Some(OutputColor::Color), _) => "color",
                (None, true) => "(driver settings or driver default)",
                (None, false) => "(driver default)",
            }
        ),
    ];
    if let Some(settings) = &job.driver_settings {
        let unused = match (chosen, target) {
            (true, _) => "",
            (false, Some(_)) => " (another printer: not used)",
            (false, None) => " (no default printer: not used)",
        };
        preview.push(format!("driver-settings={}{unused}", settings.printer()));
    }
    preview
}

/// The platform backend. No backend is available in the browser.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    /// CUPS, through `lp` and `lpstat` (Linux, macOS, BSDs).
    Cups,
    /// The Windows print spooler, given the PDF.
    WindowsPdf,
}

/// The backend of this platform, or `None` where printing is unavailable.
pub const fn backend() -> Option<Backend> {
    if cfg!(windows) {
        Some(Backend::WindowsPdf)
    } else if cfg!(all(unix, not(target_arch = "wasm32"))) {
        Some(Backend::Cups)
    } else {
        None
    }
}

/// A diagnostic command preview; creates no job file and starts no process.
/// On Windows, where no program is started, it describes the in-process job instead: `xps-print`,
/// then the printer and the PrintTicket's options as `key=value`. Submit with [`submit`],
/// rather than executing this preview. PDF bytes are supplied separately, so what a job takes
/// from its PDF (`orientation-requested` and, off macOS, `media` for landscape sheets) is not shown.
pub fn command_preview(job: &Job) -> Result<Vec<String>, Error> {
    match backend() {
        Some(Backend::Cups) => Ok(std::iter::once("lp".to_string()).chain(lp_args(job)).collect()),
        Some(Backend::WindowsPdf) => {
            #[cfg(windows)]
            let default = windows::default_printer();
            #[cfg(not(windows))]
            let default: Option<String> = None;
            Ok(windows_preview(job, default.as_deref()))
        }
        None => Err(Error::Spool("printing to a printer isn't available on this platform yet; save the print-ready PDF instead".into())),
    }
}

#[cfg(all(test, feature = "screen-testing"))]
extern crate self as craft_print;
#[cfg(all(test, feature = "screen-testing"))]
#[path = "../tests/it/main.rs"]
pub(crate) mod integration;

#[cfg(test)]
fn main() {
    craft_ui::registry!();
    craft_ui::testing::run(module_path!(), env!("CARGO_PKG_NAME"), &craft_ui::testing::Registry::of(&[register]));
}
