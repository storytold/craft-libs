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
pub mod spool;

#[cfg(any(test, windows))]
pub(crate) mod progress;
#[cfg(any(test, windows))]
pub(crate) mod sheets;
#[cfg(test)]
pub(crate) mod spool_tests;
#[cfg(test)]
pub(crate) mod tests;
#[cfg(any(test, windows))]
pub(crate) mod ticket;
#[cfg(windows)]
pub(crate) mod windows;
#[cfg(any(test, windows))]
pub(crate) mod xml;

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
    /// paper tray or paper type; see [`printer_options`]. CUPS only.
    pub options: Vec<(String, String)>,
    /// The settings chosen in the Windows printer driver's own dialog ([`driver_settings_dialog`]),
    /// for this job only: media type, print quality and the driver's other options. The job's
    /// own copies, collation, paper, orientation and scaling win over them, and so do `duplex`
    /// when it is `Some` and `grayscale` when it is on; the dialog's pages per sheet, binding and
    /// poster features are removed from them. A job printed on a printer of another name than the
    /// one they were chosen for prints without them. Windows only; CUPS ignores them.
    pub driver_settings: Option<DriverSettings>,
}

/// The settings a Windows printer driver's own dialog returned for one printer
/// ([`driver_settings_dialog`]): its DEVMODE, private part included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverSettings {
    printer: String,
    dev_mode: rgb::DevMode,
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
    opt(match job.scaling {
        Scaling::Exact => "fit-to-page=false",
        // PWG 5100.13 §6.2.5: auto-fit fits oversized pages and leaves smaller pages unscaled.
        Scaling::ShrinkToFit => "print-scaling=auto-fit",
    });
    let mut tray_named = false;
    for (key, value) in &job.options {
        // Driver options are PPD keywords; anything else is not something lp can be given.
        if is_ppd_keyword(key) && is_ppd_keyword(value) && !HANDLED_OPTIONS.contains(&key.as_str()) {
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

/// One of the printer driver's job options (a PPD `OpenUI` entry), such as the paper tray.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrinterOption {
    /// The PPD keyword (`InputSlot`).
    pub key: String,
    /// What the driver calls it (`Paper tray`); the keyword when it gives no name.
    pub label: String,
    /// The driver's group (`Paper Handling`); empty outside a group.
    pub group: String,
    /// The choices: keyword and label (`Tray2`, `Tray 2`).
    pub choices: Vec<(String, String)>,
    /// The choice the printer uses when a job doesn't say.
    pub default: String,
}

/// Options Craft's Print dialog sets itself (paper, two-sided, collation), so the driver's
/// copies of them are neither shown nor sent.
pub const HANDLED_OPTIONS: &[&str] = &["PageSize", "PageRegion", "Duplex", "Collate", "ImageableArea", "PaperDimension"];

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
/// options Craft sets itself ([`HANDLED_OPTIONS`]). Lenient: malformed lines are skipped.
pub fn parse_ppd(ppd: &str) -> Vec<PrinterOption> {
    let mut out: Vec<PrinterOption> = Vec::new();
    let (mut group, mut group_key) = (String::new(), String::new());
    let mut open: Option<PrinterOption> = None;
    for line in ppd.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("*OpenGroup:") {
            let (k, l) = name_label(rest);
            (group_key, group) = (k.to_string(), ppd_label(l));
        } else if line.starts_with("*CloseGroup") {
            (group_key, group) = (String::new(), String::new());
        } else if let Some(rest) = line.strip_prefix("*OpenUI") {
            let Some((head, _kind)) = rest.trim().rsplit_once(':') else { continue };
            let (key, label) = name_label(head.trim().trim_start_matches('*'));
            open = is_ppd_keyword(key).then(|| PrinterOption {
                key: key.to_string(),
                label: ppd_label(label),
                group: group.clone(),
                choices: Vec::new(),
                default: String::new(),
            });
        } else if line.starts_with("*CloseUI") {
            if let Some(o) = open.take()
                && !o.choices.is_empty()
                && group_key != "InstallableOptions"
                && !HANDLED_OPTIONS.contains(&o.key.as_str())
                && out.len() < MAX_OPTIONS
            {
                out.push(o);
            }
        } else if let Some(o) = open.as_mut() {
            let Some(rest) = line.strip_prefix('*') else { continue };
            if let Some(value) = rest.strip_prefix("Default").and_then(|r| r.strip_prefix(o.key.as_str())).and_then(|r| r.strip_prefix(':')) {
                o.default = value.trim().to_string();
            } else if let Some(rest) = rest.strip_prefix(o.key.as_str()).and_then(|r| r.strip_prefix(' ')) {
                // `*InputSlot Tray2/Tray 2: "<< ... >>"`; the code after the colon is the driver's.
                let head = rest.split_once(':').map_or(rest, |(h, _)| h);
                let (choice, label) = name_label(head);
                if is_ppd_keyword(choice) && o.choices.len() < MAX_CHOICES && o.choices.iter().all(|(c, _)| c != choice) {
                    o.choices.push((choice.to_string(), ppd_label(label)));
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
            let (head, choices) = l.split_once(':')?;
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

/// A PPD's text: UTF-8, or ISO Latin-1 (the PPD default) when it isn't valid UTF-8.
pub fn ppd_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// The driver's job options for a printer (CUPS: its PPD, with the queue's current defaults);
/// empty when it has none or on other platforms. Reads files and runs `lpoptions`, so call it
/// when the user asks, not every frame.
pub fn printer_options(printer: &str) -> Vec<PrinterOption> {
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        // Queue names never contain `/`; anything else is not a queue and not a path to follow.
        if !is_ppd_keyword(printer) {
            return Vec::new();
        }
        const PPD_CAP: u64 = 16 << 20;
        let ppd = std::fs::File::open(format!("/etc/cups/ppd/{printer}.ppd")).ok().and_then(|f| {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            f.take(PPD_CAP).read_to_end(&mut bytes).ok().map(|_| bytes)
        });
        let mut options = ppd.map(|b| parse_ppd(&ppd_text(&b))).unwrap_or_default();
        let current = queue_defaults(std::process::Command::new("lpoptions").args(["-p", printer, "-l"]), QUEUES_LIMIT);
        apply_queue_defaults(&mut options, &current);
        options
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
/// job, with the job's copies and collation. `Ok(true)`: the user chose OK and
/// `job.driver_settings` holds the new settings. `Ok(false)`: the user canceled, or the dialog
/// returned the settings it opened on unchanged (some drivers return OK from Cancel), and the job
/// is unchanged. The settings are kept in the job only; unlike [`open_printer_preferences`],
/// craft-print does not save them as the printer's defaults.
///
/// The paper, orientation and scaling the job's ticket sets are its own, whatever the dialog
/// shows. An error says which step failed: the printer, reading the driver's settings, or the
/// dialog itself (a driver without one). Other platforms return an error.
pub fn driver_settings_dialog(job: &mut Job, parent: Option<isize>) -> Result<bool, Error> {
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

/// [`driver_settings_dialog`] with the default printer, the settings the dialog opens on
/// (`seed`) and the dialog supplied, so tests can stand in for the driver. A job's printer is
/// used as it is named, an empty name included, as when the job is printed.
#[cfg(any(test, windows))]
pub(crate) fn dialog_via(
    job: &mut Job,
    default: Option<String>,
    seed: impl FnOnce(&Job, &str) -> Result<Seed, Error>,
    dialog: impl FnOnce(&str, &rgb::DevMode) -> rgb::Result<Option<rgb::DevMode>>,
) -> Result<bool, Error> {
    let printer = match &job.printer {
        Some(printer) => printer.clone(),
        None => default.filter(|p| !p.is_empty()).ok_or_else(|| Error::Spool("there is no default printer; choose a printer".into()))?,
    };
    let seed = seed(job, &printer)?;
    match dialog(&printer, &seed.dev_mode) {
        // Some drivers return OK from Cancel with the settings they were given, so settings that
        // come back unchanged leave the job as it is, unless they replace earlier settings the
        // driver can no longer read.
        Ok(Some(dev_mode)) if dev_mode == seed.dev_mode && !seed.replaces_unreadable => Ok(false),
        Ok(Some(dev_mode)) => {
            job.driver_settings = Some(DriverSettings::new(printer, dev_mode));
            Ok(true)
        }
        Ok(None) => Ok(false),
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

/// The queue's current choices from `lpoptions -p NAME -l`, run like the `lpstat` commands: its
/// output capped, and given `limit` to answer (none when it doesn't).
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn queue_defaults(command: &mut std::process::Command, limit: std::time::Duration) -> Vec<(String, String)> {
    output_within(command, limit, &Clock::REAL).map(|out| parse_lpoptions(&String::from_utf8_lossy(&out))).unwrap_or_default()
}

/// The most of a command's output that is read: far more than any `lpstat` listing.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
const OUTPUT_CAP: u64 = 4 << 20;

/// The time [`output_within`] keeps a command's limit against (`now`), and how it waits before
/// it checks on the command again (`pause`).
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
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
/// not connected. The exit status is not checked, as `Command::output` leaves it to the caller.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn output_within(command: &mut std::process::Command, limit: std::time::Duration, clock: &Clock<'_>) -> std::io::Result<Vec<u8>> {
    // Let the reader collect output written just before a discovery command exits.
    output_before(command, (clock.now)() + limit, std::time::Duration::from_millis(100), clock)
}

/// Read a subprocess by an absolute deadline, optionally allowing its output reader to finish
/// after the process has exited. A process still running at the deadline is killed and reaped.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
fn output_before(
    command: &mut std::process::Command,
    deadline: std::time::Instant,
    output_grace: std::time::Duration,
    clock: &Clock<'_>,
) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    use std::process::Stdio;
    let timed_out = || std::io::Error::new(std::io::ErrorKind::TimedOut, "the command did not answer before its deadline");
    if (clock.now)() >= deadline {
        return Err(timed_out());
    }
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
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                let left = deadline.saturating_duration_since((clock.now)()).max(output_grace);
                return match rx.recv_timeout(left) {
                    Ok(read) => read,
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

/// Authentication checks share the original watch deadline across all `lpstat` invocations.
#[cfg(any(test, target_os = "macos"))]
fn auth_probe_output(command: &mut std::process::Command, deadline: std::time::Instant, clock: &Clock<'_>) -> std::io::Result<Vec<u8>> {
    output_before(command, deadline, std::time::Duration::ZERO, clock)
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
#[cfg(any(test, windows, all(unix, not(target_arch = "wasm32"))))]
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

/// [`submit`] with Windows sheet-processing progress: `(processed, sheets)` before the first
/// sheet and after each sheet is successfully added to the native print job. Counts refer to
/// source PDF sheets, regardless of copies or duplex, except for collated copies on a driver
/// that can't collate: every copy's sheets are sent, in one job or a job per copy, and counted
/// together. CUPS reports no progress.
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
    #[cfg(all(unix, not(target_arch = "wasm32")))]
    {
        let _ = progress;
        // macOS: go through Apple's print system, like Preview, so queues that need a sign-in
        // (PaperCut, Windows print servers) get the credentials saved in the keychain. `lp`
        // never reads the keychain, and such a job would wait for authentication forever.
        #[cfg(target_os = "macos")]
        if job.printer.is_some() {
            match macos_native::submit(pdf, job, cancel) {
                Ok(message) => return Ok(message),
                // Cancelled, or PrintCore took the job and then failed: `lp` must not send it again.
                Err(macos_native::Failure::Final(e)) => return Err(e),
                Err(macos_native::Failure::Fallback(e)) => log::warn!("native macOS print submission failed, falling back to lp: {e}"),
            }
        }
        let message = submit_via(std::process::Command::new("lp"), pdf, job, cancel)?;
        #[cfg(target_os = "macos")]
        let message = macos_auth::follow_up(message, job);
        Ok(message)
    }
    #[cfg(windows)]
    {
        windows::submit_with_progress(pdf, job, progress, cancel)
    }
    #[cfg(not(any(windows, all(unix, not(target_arch = "wasm32")))))]
    {
        let _ = (pdf, job, progress, cancel);
        Err(Error::Spool("printing to a printer isn't available on this platform yet; save the print-ready PDF instead".into()))
    }
}

/// [`submit`] with the spooler command given, so tests can stand in for `lp`.
///
/// The job goes to `lp` on stdin, never through a file: a predictable job folder in a shared
/// temp directory lets another local user read printed documents or swap the file before `lp`
/// reads it.
#[cfg(any(test, all(unix, not(target_arch = "wasm32"))))]
pub(crate) fn submit_via(mut lp: std::process::Command, pdf: &[u8], job: &Job, cancel: &Cancel) -> Result<String, Error> {
    use std::io::Write;
    use std::process::Stdio;
    cancel.start_sending()?;
    let mut child = lp
        .args(lp_args(job))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Spool(format!("the print spooler is not available: {e}")))?;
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
                Err(Error::Spool(format!("the print job could not be sent to the spooler: {e}")))
            }
        }
    });
    let (fed, out) = fed_and_out?;
    let out = out.map_err(|e| Error::Spool(format!("the print spooler is not available: {e}")))?;
    if !out.status.success() {
        // `lp` may refuse before reading the job (an unknown printer); its message says why,
        // and the broken pipe that leaves behind does not.
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(Error::Spool(if err.is_empty() { "the print job was refused".into() } else { err }));
    }
    match fed {
        Ok(Ok(())) => Ok(job_message(&out.stdout)),
        Ok(Err(e)) => Err(Error::Spool(format!("the print job could not be sent to the spooler: {e}"))),
        Err(_) => Err(Error::Spool("the print job could not be sent to the spooler".into())),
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
            match (job.grayscale, chosen) {
                (true, _) => "monochrome",
                (false, true) => "(driver settings or driver default)",
                (false, false) => "(driver default)",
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
/// rather than executing this preview. PDF bytes are supplied separately.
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

/// Queues that need a sign-in (PaperCut, Windows print servers, `AuthInfoRequired`) hold an
/// `lp` job as `cups-held-for-authentication`: `lp` has no way to show the macOS password
/// prompt, so the job would wait forever while the app reports success. Spot that and open the
/// queue's window, where macOS asks for the credentials (and can keep them in the keychain).
#[cfg(target_os = "macos")]
mod macos_auth {
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// The request id `lp` printed (`request id is Office-42 (1 file(s))`).
    pub(super) fn request_id(message: &str) -> Option<&str> {
        message.split_once("request id is ").and_then(|(_, rest)| rest.split_whitespace().next())
    }

    /// Whether the `lpstat -l -o <queue>` listing shows job `id` held for authentication. A job's
    /// record is its first line (starting with the id) and the indented lines under it.
    pub(super) fn held_for_auth(listing: &str, id: &str) -> Option<bool> {
        let mut lines = listing.lines().skip_while(|l| l.split_whitespace().next() != Some(id));
        lines.next()?;
        Some(lines.take_while(|l| l.starts_with(char::is_whitespace)).any(|l| l.contains("held-for-authentication")))
    }

    pub(super) fn follow_up(message: String, job: &super::Job) -> String {
        let Some(id) = request_id(&message).map(str::to_owned) else { return message };
        let Some((queue, _)) = id.rsplit_once('-') else { return message };
        let queue = job.printer.clone().unwrap_or_else(|| queue.to_owned());
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let mut probe = Command::new("lpstat");
            probe.args(["-l", "-o", &queue]);
            let Ok(out) = super::auth_probe_output(&mut probe, deadline, &super::Clock::REAL) else { break };
            match held_for_auth(&String::from_utf8_lossy(&out), &id) {
                Some(true) => {
                    return if open_queue(&queue) {
                        format!(
                            "{message} — waiting for printer sign-in: click Resume (↻) in the printer queue window and enter your credentials (tick \"Remember in keychain\")"
                        )
                    } else {
                        format!(
                            "{message} — waiting for printer sign-in: open System Settings › Printers & Scanners › {queue} › Printer Queue…, click Resume (↻) and enter your credentials"
                        )
                    };
                }
                Some(false) => {
                    std::thread::sleep(deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(300)));
                }
                None => break, // already printed or gone
            }
        }
        message
    }

    /// Opens the queue's window, or Printers & Scanners settings; false when neither opened.
    fn open_queue(printer: &str) -> bool {
        let opened = |target: &str| Command::new("open").arg(target).status().is_ok_and(|s| s.success());
        let home = std::env::var("HOME").unwrap_or_default();
        let app = format!("{home}/Library/Printers/{printer}.app");
        (std::path::Path::new(&app).exists() && opened(&app)) || opened("x-apple.systempreferences:com.apple.Print-Scan-Settings.extension")
    }
}

/// Submission through PrintCore (`PMPrinterPrintWithFile`), which attaches keychain credentials
/// for authenticated queues the way every native macOS app's print dialog does.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos_native {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU64, Ordering};
    type CFRef = *const c_void;
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn PMPrinterCreateFromPrinterID(id: CFRef) -> CFRef;
        fn PMCreateSession(out: *mut CFRef) -> i32;
        fn PMSessionSetCurrentPMPrinter(session: CFRef, printer: CFRef) -> i32;
        fn PMCreatePrintSettings(out: *mut CFRef) -> i32;
        fn PMSessionDefaultPrintSettings(session: CFRef, settings: CFRef) -> i32;
        fn PMPrintSettingsSetJobName(s: CFRef, name: CFRef) -> i32;
        fn PMSetCopies(s: CFRef, copies: u32, lock: u8) -> i32;
        fn PMSetCollate(s: CFRef, collate: u8) -> i32;
        fn PMPrintSettingsSetValue(s: CFRef, key: CFRef, value: CFRef, locked: u8) -> i32;
        fn PMPrinterPrintWithFile(p: CFRef, s: CFRef, f: CFRef, mime: CFRef, url: CFRef) -> i32;
        fn PMRelease(o: CFRef) -> i32;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFStringCreateWithBytes(a: CFRef, b: *const u8, n: isize, enc: u32, bom: u8) -> CFRef;
        fn CFURLCreateFromFileSystemRepresentation(a: CFRef, b: *const u8, n: isize, dir: u8) -> CFRef;
        fn CFRelease(o: CFRef);
    }

    /// How a native submission failed.
    pub(super) enum Failure {
        /// Nothing reached PrintCore: `lp` may try.
        Fallback(String),
        /// Cancelled, or PrintCore was asked to print and failed: nothing else may send the job.
        Final(super::Error),
    }

    /// A Core Foundation object, released on drop. Never null: [`Cf::new`] refuses null.
    struct Cf(CFRef);
    impl Cf {
        fn new(r: CFRef, what: &str) -> Result<Cf, Failure> {
            if r.is_null() { Err(Failure::Fallback(format!("couldn't create {what}"))) } else { Ok(Cf(r)) }
        }
    }
    impl Drop for Cf {
        fn drop(&mut self) {
            unsafe { CFRelease(self.0) }
        }
    }
    /// A PrintCore object, released with `PMRelease` on drop. Never null.
    struct Pm(CFRef);
    impl Drop for Pm {
        fn drop(&mut self) {
            unsafe { PMRelease(self.0) };
        }
    }
    fn cfstr(s: &str) -> Result<Cf, Failure> {
        Cf::new(unsafe { CFStringCreateWithBytes(std::ptr::null(), s.as_ptr(), s.len() as isize, 0x0800_0100, 0) }, "a string")
    }
    fn check(status: i32, what: &str) -> Result<(), Failure> {
        if status == 0 { Ok(()) } else { Err(Failure::Fallback(format!("{what} failed ({status})"))) }
    }

    /// The private job folder, removed however submission ends. Only a folder this call created
    /// is owned (and removed).
    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn create() -> Result<TempDir, Failure> {
            use std::os::unix::fs::DirBuilderExt;
            static SEQ: AtomicU64 = AtomicU64::new(0);
            // The per-user $TMPDIR is private to this user on macOS; the folder is owner-only on
            // top of that. `create` fails on an existing path, so a clash is retried, never shared.
            for _ in 0..16 {
                let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
                let path = std::env::temp_dir().join(format!("craft-print-{}-{nanos}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
                match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                    Ok(()) => return Ok(TempDir(path)),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(Failure::Fallback(e.to_string())),
                }
            }
            Err(Failure::Fallback("couldn't create a private print folder".into()))
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn submit(pdf: &[u8], job: &super::Job, cancel: &super::Cancel) -> Result<String, Failure> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let printer_name = job.printer.as_deref().ok_or_else(|| Failure::Fallback("no printer".into()))?;
        // PrintCore takes a file.
        let dir = TempDir::create()?;
        let path = dir.0.join("job.pdf");
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(pdf))
            .map_err(|e| Failure::Fallback(e.to_string()))?;

        let id = cfstr(printer_name)?;
        let printer = unsafe { PMPrinterCreateFromPrinterID(id.0) };
        if printer.is_null() {
            return Err(Failure::Fallback(format!("unknown printer {printer_name}")));
        }
        let printer = Pm(printer);
        // Settings start from the printer's own defaults (duplex, paper…); the job's choices go on top.
        let mut session: CFRef = std::ptr::null();
        check(unsafe { PMCreateSession(&mut session) }, "PMCreateSession")?;
        if session.is_null() {
            return Err(Failure::Fallback("PMCreateSession returned no session".into()));
        }
        let session = Pm(session);
        check(unsafe { PMSessionSetCurrentPMPrinter(session.0, printer.0) }, "PMSessionSetCurrentPMPrinter")?;
        let mut settings: CFRef = std::ptr::null();
        check(unsafe { PMCreatePrintSettings(&mut settings) }, "PMCreatePrintSettings")?;
        if settings.is_null() {
            return Err(Failure::Fallback("PMCreatePrintSettings returned no settings".into()));
        }
        let settings = Pm(settings);
        check(unsafe { PMSessionDefaultPrintSettings(session.0, settings.0) }, "PMSessionDefaultPrintSettings")?;
        let title = cfstr(&job.title)?;
        check(unsafe { PMPrintSettingsSetJobName(settings.0, title.0) }, "PMPrintSettingsSetJobName")?;
        check(unsafe { PMSetCopies(settings.0, job.copies.clamp(1, 999), 0) }, "PMSetCopies")?;
        check(unsafe { PMSetCollate(settings.0, u8::from(job.collate)) }, "PMSetCollate")?;
        // The same CUPS options `lp -o` would get; PrintCore passes them on to the job.
        let args = super::lp_args(job);
        let mut it = args.iter();
        while let Some(arg) = it.next() {
            if arg == "-o"
                && let Some((k, v)) = it.next().and_then(|o| o.split_once('='))
            {
                let (key, value) = (cfstr(k)?, cfstr(v)?);
                check(unsafe { PMPrintSettingsSetValue(settings.0, key.0, value.0, 0) }, &format!("setting {k}"))?;
            }
        }
        let bytes = path.as_os_str().as_encoded_bytes();
        let url =
            Cf::new(unsafe { CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, 0) }, "the file URL")?;
        let mime = cfstr("application/pdf")?;
        // Cancellable until here; from now on the job may reach the spooler.
        cancel.start_sending().map_err(Failure::Final)?;
        let status = unsafe { PMPrinterPrintWithFile(printer.0, settings.0, std::ptr::null(), mime.0, url.0) };
        if status != 0 {
            return Err(Failure::Final(super::Error::Spool(format!("PMPrinterPrintWithFile failed ({status})"))));
        }
        Ok(format!("sent to {printer_name}"))
    }
}

#[cfg(all(test, target_os = "macos"))]
mod macos_auth_tests {
    use super::macos_auth::{held_for_auth, request_id};
    use craft_ui::testing::trial;

    const LISTING: &str = "Office-41               larry            1024   Mon Nov 30 12:47:42 2026\n\tStatus: \n\tAlerts: job-printing\nOffice-42               larry            1024   Mon Nov 30 12:57:39 2026\n\tStatus: \n\tAlerts: cups-held-for-authentication\n";

    #[trial]
    fn reads_the_request_id() {
        assert_eq!(request_id("request id is Office-42 (1 file(s))"), Some("Office-42"));
        assert_eq!(request_id("spooled"), None);
    }

    #[trial]
    fn matches_the_submitted_job_only() {
        assert_eq!(held_for_auth(LISTING, "Office-42"), Some(true));
        assert_eq!(held_for_auth(LISTING, "Office-41"), Some(false));
        assert_eq!(held_for_auth(LISTING, "Office-4"), None);
    }
}
