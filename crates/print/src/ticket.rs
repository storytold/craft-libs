//! The Windows job's PrintTicket, and what is read back from the driver's: plain XML and
//! numbers, so it is tested on every platform. The calls that hand them to the driver are in
//! `windows.rs`.

mod konica;
pub(crate) mod paper_sizes;

use crate::Error;
use crate::windows_paper::PAPER_TOLERANCE;
use crate::{Duplex, Job, OutputColor};

pub(crate) const NS_PSF: &str = "http://schemas.microsoft.com/windows/2003/08/printing/printschemaframework";
pub(crate) const NS_PSK: &str = "http://schemas.microsoft.com/windows/2003/08/printing/printschemakeywords";

fn spool_error(e: impl std::fmt::Display) -> Error {
    Error::Spool(e.to_string())
}

/// Points to micrometres; `None` for a size no printer takes (at most 200 inches, so the
/// conversion can't overflow).
pub(crate) fn micrometres(points: f64) -> Option<u32> {
    (points.is_finite() && points > 0.0 && points <= 14_400.0).then(|| (points * 25_400.0 / 72.0).round() as u32)
}

/// Micrometres to points, neither rounded nor checked against the longest sheet.
pub(crate) fn points(micrometres: u32) -> f64 {
    f64::from(micrometres) * 72.0 / 25_400.0
}

/// A `PageMediaSize` option of a driver's PrintCapabilities, as the driver gives it: its sides in
/// micrometres (zero for a side the driver keeps elsewhere), its display name, and the standard
/// name of the size when the option is a schema keyword.
#[cfg(any(windows, test))]
pub(crate) struct MediaOffer<'a> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) display_name: Option<&'a str>,
    pub(crate) standard_name: Option<String>,
}

#[cfg(any(windows, test))]
impl MediaOffer<'_> {
    /// Convert a complete 1–200 inch size to points. Prefer the driver's name over a size label.
    pub(crate) fn paper(self) -> Option<crate::PrinterPaper> {
        let width = f64::from(self.width) * 72.0 / 25_400.0;
        let height = f64::from(self.height) * 72.0 / 25_400.0;
        if !(72.0..=14_400.0).contains(&width) || !(72.0..=14_400.0).contains(&height) {
            return None;
        }
        let name = self.display_name.map(str::to_string).or(self.standard_name).unwrap_or_else(|| format!("{width:.1} x {height:.1} pt"));
        let (width, height) = ((width * 100.0).round() / 100.0, (height * 100.0).round() / 100.0);
        Some(crate::PrinterPaper { name, width, height })
    }
}

/// The legacy dimensions-only catalog lists a repeated label and geometry once.
#[cfg(any(windows, test))]
pub(crate) fn paper_catalog<'a>(offers: impl IntoIterator<Item = MediaOffer<'a>>) -> Vec<crate::PrinterPaper> {
    let mut papers: Vec<crate::PrinterPaper> = Vec::new();
    for paper in offers.into_iter().filter_map(MediaOffer::paper) {
        if !papers.iter().any(|p| same_display_paper(p, &paper)) {
            papers.push(paper);
        }
    }
    papers
}

#[cfg(any(windows, test))]
pub(crate) fn same_display_paper(a: &crate::PrinterPaper, b: &crate::PrinterPaper) -> bool {
    a.name == b.name && (a.width - b.width).abs() < 0.1 && (a.height - b.height).abs() < 0.1
}

/// The PrintTicket the job asks for: the job's options, the orientation, and no scaling (the
/// sheets are laid out at their final size; `sheets.rs` reframes them for shrink-to-fit). The
/// paper is merged in separately, as the driver's own option. Only schema keywords and bounded
/// numbers go into the XML; the printer name and the document title never do. Two-sided is left
/// out when the job doesn't set it, so the queue's default applies.
#[cfg(test)]
pub(crate) fn ticket_xml(job: &Job, landscape: bool) -> String {
    ticket_xml_for_duplex(job, landscape, false)
}

/// [`ticket_xml_with`] asking for grey as `Monochrome`, as every ticket did before drivers with
/// only `Grayscale` were asked for that.
#[cfg(test)]
pub(crate) fn ticket_xml_for_duplex(job: &Job, landscape: bool, document_only: bool) -> String {
    ticket_xml_with(job, landscape, document_only, Grey::Monochrome)
}

/// The Print Schema option a ticket asks for grey output with (`PageOutputColor`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grey {
    Monochrome,
    Grayscale,
}

/// The grey option to ask this driver for: `Grayscale` when its PrintCapabilities list that and
/// not `Monochrome` (Windows drops an option the driver doesn't list when it validates the
/// ticket, and the driver's default, colour, comes back); `Monochrome` otherwise, also when the
/// capabilities can't be read.
pub(crate) fn grey_option(capabilities_xml: &str) -> Grey {
    let Ok(document) = roxmltree::Document::parse(capabilities_xml) else { return Grey::Monochrome };
    let root = document.root_element();
    let offers = |option: &str| {
        root.children()
            .filter(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageOutputColor"))
            .flat_map(|f| f.children().filter(|n| n.has_tag_name((NS_PSF, "Option"))))
            .any(|n| named(n, option))
    };
    if offers("Grayscale") && !offers("Monochrome") { Grey::Grayscale } else { Grey::Monochrome }
}

/// Build the job's PrintTicket XML with orientation, copies, collation and no scaling.
/// `document_only` selects `DocumentDuplex`; otherwise an explicit duplex choice uses
/// `JobDuplexAllDocumentsContiguously`. With no duplex choice, neither feature is emitted.
/// Grayscale asks for `grey` ([`grey_option`]); colour asks for nothing, so the driver's own
/// colour setting stands. Paper is added separately by the caller. The caller reads
/// capabilities before choosing the feature and returns an error when those capabilities
/// cannot be read.
pub(crate) fn ticket_xml_with(job: &Job, landscape: bool, document_only: bool, grey: Grey) -> String {
    ticket_with_options(job, landscape, standard_duplex(job.duplex, document_only), grey)
}

fn standard_duplex(choice: Option<Duplex>, document_only: bool) -> String {
    match choice {
        None => String::new(),
        Some(duplex) => {
            let option = standard_binding(duplex);
            let feature = if document_only { "DocumentDuplex" } else { "JobDuplexAllDocumentsContiguously" };
            format!("\n <psf:Feature name=\"psk:{feature}\"><psf:Option name=\"psk:{option}\"/></psf:Feature>")
        }
    }
}

/// Prefer the standard option when available, otherwise ask the signed driver's private feature.
pub(crate) fn driver_xml(job: &Job, landscape: bool, capabilities: &str) -> Result<String, Error> {
    let document = crate::xml::parse(capabilities).map_err(spool_error)?;
    let document_only = document_duplex_only(capabilities, job.duplex);
    let duplex = match job.duplex {
        Some(d)
            if konica::present(&document)
                && !document_only
                && !duplex_option(&document, "JobDuplexAllDocumentsContiguously", standard_binding(d)) =>
        {
            konica::request(&document, d, landscape)?
        }
        _ => standard_duplex(job.duplex, document_only),
    };
    Ok(ticket_with_options(job, landscape, duplex, grey_option(capabilities)))
}

fn standard_binding(duplex: Duplex) -> &'static str {
    match duplex {
        Duplex::Off => "OneSided",
        Duplex::LongEdge => "TwoSidedLongEdge",
        Duplex::ShortEdge => "TwoSidedShortEdge",
    }
}

fn ticket_with_options(job: &Job, landscape: bool, duplex: String, grey: Grey) -> String {
    let orientation = if landscape { "Landscape" } else { "Portrait" };
    let collate = if job.collate { "Collated" } else { "Uncollated" };
    let color = match (job.output_color(), grey) {
        (None, _) => "",
        (Some(OutputColor::Color), _) => "\n <psf:Feature name=\"psk:PageOutputColor\"><psf:Option name=\"psk:Color\"/></psf:Feature>",
        (Some(OutputColor::Monochrome), Grey::Monochrome) => {
            "\n <psf:Feature name=\"psk:PageOutputColor\"><psf:Option name=\"psk:Monochrome\"/></psf:Feature>"
        }
        (Some(OutputColor::Monochrome), Grey::Grayscale) => {
            "\n <psf:Feature name=\"psk:PageOutputColor\"><psf:Option name=\"psk:Grayscale\"/></psf:Feature>"
        }
    };
    let copies = job.copies.clamp(1, 999);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<psf:PrintTicket version="1" xmlns:psf="{NS_PSF}" xmlns:psk="{NS_PSK}" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">
 <psf:ParameterInit name="psk:JobCopiesAllDocuments"><psf:Value xsi:type="xsd:integer">{copies}</psf:Value></psf:ParameterInit>
 <psf:Feature name="psk:DocumentCollate"><psf:Option name="psk:{collate}"/></psf:Feature>{duplex}{color}
 <psf:Feature name="psk:PageScaling"><psf:Option name="psk:None"/></psf:Feature>
 <psf:Feature name="psk:PageOrientation"><psf:Option name="psk:{orientation}"/></psf:Feature>
</psf:PrintTicket>"#
    )
}

/// Whether the job's own ticket decides the Print Schema feature or parameter `name`, so the
/// driver dialog's value for it is left out ([`driver_settings_xml`]): copies, collation, paper,
/// orientation and scaling always; two-sided and colour when the job sets them.
/// Pages per sheet, binding (booklets included) and posters are left out too: they change the
/// size and the number of the sheets, which the job's own size and its copies rely on. The
/// parameters of these features start with their feature's name. Only the ticket's features are
/// removed: a driver that also keeps one of them in its private settings, which are kept, can
/// still apply it from there.
fn job_decides(name: &str, job: &Job) -> bool {
    matches!(
        name,
        "JobCopiesAllDocuments" | "DocumentCopiesAllPages" | "PageCopies" | "JobCollateAllDocuments" | "DocumentCollate" | "PageOrientation"
    ) || ["PageMediaSize", "PageScaling", "JobNUpAllDocumentsContiguously", "DocumentNUp", "JobBindAllDocuments", "DocumentBinding", "PagePoster"]
        .iter()
        .any(|feature| name.starts_with(feature))
        || (job.duplex.is_some() && matches!(name, "JobDuplexAllDocumentsContiguously" | "DocumentDuplex"))
        || (job.output_color().is_some() && name == "PageOutputColor")
}

/// `xml` without the Print Schema features and parameter initializers directly under its root
/// whose names `drop` picks. Everything else, vendor features and the driver's private settings
/// included, is kept as it is written.
fn without_schema_names(xml: &str, drop: impl Fn(&str) -> bool) -> Result<String, Error> {
    let unreadable = || spool_error("the printer driver's settings are not a PrintTicket it can read; choose them again in its dialog");
    let document = roxmltree::Document::parse(xml).map_err(|_| unreadable())?;
    let root = document.root_element();
    if !root.has_tag_name((NS_PSF, "PrintTicket")) {
        return Err(unreadable());
    }
    let mut out = String::with_capacity(xml.len());
    let mut copied = 0;
    for node in root.children().filter(|n| n.has_tag_name((NS_PSF, "Feature")) || n.has_tag_name((NS_PSF, "ParameterInit"))) {
        let Some(value) = node.attribute("name") else { continue };
        let (prefix, local) = value.split_once(':').map_or((None, value), |(p, n)| (Some(p), n));
        if node.lookup_namespace_uri(prefix) == Some(NS_PSK) && drop(local) {
            let range = node.range();
            out.push_str(xml.get(copied..range.start).ok_or_else(unreadable)?);
            copied = range.end;
        }
    }
    out.push_str(xml.get(copied..).ok_or_else(unreadable)?);
    Ok(out)
}

/// The ticket of the settings chosen in the printer driver's dialog, as Windows converted them,
/// without what the job's own ticket decides ([`job_decides`]): merged before the job's ticket,
/// they keep the driver's other options (media type, quality, its private settings) and cannot
/// pull the paper, the copies or a two-sided or grayscale choice of the job away from it.
pub(crate) fn driver_settings_xml(converted: &str, job: &Job) -> Result<String, Error> {
    without_schema_names(converted, |name| job_decides(name, job))
}

/// The job's options for the printer driver's dialog to open on: its copies and collation from
/// [`ticket_xml_with`], and its grey (`grey`, [`grey_option`]) when it asks for grayscale, so the
/// dialog shows the colour the job prints in and the settings it returns hold grey too. The
/// orientation and scaling come from the sheets when the job is printed. The job's two-sided
/// choice is left out: the settings the dialog returns are kept, and a value of the job's in them
/// would apply as the dialog's own once the job leaves that choice open. Grey in them does too,
/// as a grey the user kept in the dialog; the app shows it in its own control
/// ([`crate::DriverChoices`]).
pub(crate) fn dialog_xml(job: &Job, grey: Grey) -> Result<String, Error> {
    without_schema_names(&ticket_xml_with(job, false, false, grey), |name| {
        !(matches!(name, "JobCopiesAllDocuments" | "DocumentCollate") || (job.output_color().is_some() && name == "PageOutputColor"))
    })
}

fn gray_option_in(root: roxmltree::Node<'_, '_>) -> bool {
    root.children()
        .find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageOutputColor"))
        .and_then(|f| f.children().find(|n| n.has_tag_name((NS_PSF, "Option"))))
        .is_some_and(|n| named(n, "Monochrome") || named(n, "Grayscale"))
}

/// Whether the ticket's PageOutputColor option names colour output (`psk:Color`).
fn colour_option_in(root: roxmltree::Node<'_, '_>) -> bool {
    root.children()
        .find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageOutputColor"))
        .and_then(|f| f.children().find(|n| n.has_tag_name((NS_PSF, "Option"))))
        .is_some_and(|n| named(n, "Color"))
}

/// Read the driver's standard output mode without inferring it from rendered page colors.
pub(crate) fn ticket_is_grey(xml: &str) -> Result<bool, Error> {
    Ok(gray_option_in(crate::xml::parse(xml).map_err(spool_error)?.root_element()))
}

/// A checked grayscale request can rely on page content only when the caller supplied gray pages
/// and the driver won't retain its grayscale setting. Report that case to the caller, since the
/// driver still controls toner and accounting. Otherwise, with the `rewrites` (the `pdf-rewrite`
/// feature), dropping a supported request is an error; without them the pages are not converted,
/// so the job prints in the colour the driver kept and `false` says nothing was made grey.
pub(crate) fn verify_chosen_grey(validated: &str, capabilities_xml: &str, job: &Job, rewrites: bool) -> Result<bool, Error> {
    if !job.grayscale || offered(capabilities_xml).grey != Some(true) || ticket_is_grey(validated)? {
        return Ok(false);
    }
    if job.grey_pages {
        Ok(true)
    } else if rewrites {
        Err(spool_error(
            "the printer's driver kept the colour chosen in its dialog over this job's grayscale; nothing was sent (choose grey in the printer's Properties, or turn grayscale off)",
        ))
    } else {
        Ok(false)
    }
}

/// What the driver's grayscale choice came to, for a job that asks for grayscale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GreyNote {
    /// Nothing to say: the job does not ask for grayscale, or the driver prints grey.
    Quiet,
    /// The pages are grey already, and the driver kept its colour mode.
    GreyPagesColorMode,
    /// The pages stay in colour because this build does not convert them, and the driver kept
    /// its colour mode too.
    ColorPages,
    /// The pages were grey already, and the driver's final colour mode cannot be read, so the
    /// colour that prints is unknown. Nothing is claimed either way.
    GreyPagesUnknown,
    /// The driver's final colour mode cannot be read for a job whose pages this build does not
    /// convert, so the colour that prints is unknown. Nothing is claimed either way.
    ColorUnknown,
}

impl GreyNote {
    /// The text that ends the receipt of the job for this note.
    pub(crate) fn receipt(self) -> &'static str {
        match self {
            GreyNote::Quiet => "",
            GreyNote::GreyPagesColorMode => crate::windows_route::COLOR_MODE_KEPT,
            GreyNote::ColorPages => crate::windows_route::PAGES_IN_COLOR,
            GreyNote::GreyPagesUnknown => crate::windows_route::GREY_PAGES_COLOR_UNKNOWN,
            GreyNote::ColorUnknown => crate::windows_route::COLOR_UNKNOWN,
        }
    }
}

/// The receipt's note for a job, given the colour its final driver settings or ticket print:
/// `grey` is `Some(true)` for monochrome, `Some(false)` for colour, and `None` when the driver does
/// not name one. Only a grayscale request gets a note, and the note says what the driver's final
/// output shows: a monochrome result is not noted, colour is noted as colour, and an unnamed colour
/// is said to be unknown, never assumed to be grey or colour. `rewrites` says whether this build
/// converts the pages (the `pdf-rewrite` feature). With the rewrites a colour result is refused
/// before a receipt is made, so the colour notes here describe builds without them.
pub(crate) fn grey_receipt(job: &Job, grey: Option<bool>, rewrites: bool) -> GreyNote {
    match (job.grayscale, grey, job.grey_pages) {
        (false, _, _) | (true, Some(true), _) => GreyNote::Quiet,
        (true, Some(false), true) => GreyNote::GreyPagesColorMode,
        (true, Some(false), false) if rewrites => GreyNote::GreyPagesColorMode,
        (true, Some(false), false) => GreyNote::ColorPages,
        (true, None, true) => GreyNote::GreyPagesUnknown,
        (true, None, false) => GreyNote::ColorUnknown,
    }
}

/// Whether the ticket's PageOutputColor option names monochrome (`Some(true)`) or colour
/// (`Some(false)`); `None` when it names neither.
pub(crate) fn colour_state(xml: &str) -> Result<Option<bool>, Error> {
    let document = crate::xml::parse(xml).map_err(spool_error)?;
    let root = document.root_element();
    Ok(if gray_option_in(root) {
        Some(true)
    } else if colour_option_in(root) {
        Some(false)
    } else {
        None
    })
}

/// The grayscale note of a driver's `validated` ticket for `job`. `rewrites` says whether this
/// build converts the pages (the `pdf-rewrite` feature). Without it a job that asks for grayscale
/// with pages in colour is printed in colour and noted, not refused: the driver's own monochrome
/// request is all that is left.
pub(crate) fn grey_note(validated: &str, capabilities_xml: &str, job: &Job, rewrites: bool) -> Result<GreyNote, Error> {
    let offered = offered(capabilities_xml);
    if let Some(note) = unconverted_colour(validated, job, rewrites, offered)? {
        return Ok(note);
    }
    if !verify_chosen_grey(validated, capabilities_xml, job, rewrites)? {
        return Ok(GreyNote::Quiet);
    }
    // Grey pages the ticket does not name as monochrome: colour if it names colour, else unknown.
    Ok(if colour_state(validated)? == Some(false) { GreyNote::GreyPagesColorMode } else { GreyNote::GreyPagesUnknown })
}

/// The note for a job whose colour pages this build does not convert: a grayscale job, without
/// grey pages, whose driver ticket positively names colour output. Needs no chosen driver
/// settings, so a job that has none gets the note too. `None` when the build converts the pages
/// (`rewrites`), when the printer is monochrome-only (`offered.color == Some(false)`: its pages
/// cannot be in colour), and when the final ticket names no colour: the receipt only claims the
/// colour the driver's own output shows, never one it could only have assumed (an unknown offer,
/// or a ticket without a colour option).
pub(crate) fn unconverted_colour(validated: &str, job: &Job, rewrites: bool, offered: Offered) -> Result<Option<GreyNote>, Error> {
    let monochrome_only = offered.color == Some(false);
    let names_colour = colour_option_in(crate::xml::parse(validated).map_err(spool_error)?.root_element());
    Ok((!rewrites && !monochrome_only && job.grayscale && !job.grey_pages && names_colour).then_some(GreyNote::ColorPages))
}

/// The receipt's note for the colour that actually prints, read from the driver's final ticket or
/// DEVMODE `xml`, never from the job's request. A colour job whose output is monochrome is refused
/// by [`verify_job_options_for`] before this is read, so the note only ever describes a job that
/// printed the colour it asked for or was left in colour by a build without the rewrites.
pub(crate) fn printed_note(xml: &str, job: &Job, rewrites: bool, offered: Offered) -> Result<GreyNote, Error> {
    // A monochrome-only printer cannot print a grayscale request in colour, so its receipt says
    // nothing. Pre-grey pages are not exempt: whatever colour the final ticket names is read and
    // surfaced, even when the driver does not offer grey.
    let monochrome_only = offered.color == Some(false);
    if !job.grayscale || (monochrome_only && !job.grey_pages) {
        return Ok(GreyNote::Quiet);
    }
    Ok(grey_receipt(job, colour_state(xml)?, rewrites))
}

/// Standard paper sizes (points, portrait) and the names drivers give them. A driver can list
/// one size twice, a plotter's "ARCH D" next to a custom 24 × 36 in entry; the named one is
/// preferred (from storytold/pdfcraft#599).
const NAMED_PAPERS: &[((f64, f64), &[&str])] = &[
    ((612.0, 792.0), &["Letter", "US Letter"]),
    ((612.0, 1008.0), &["Legal", "US Legal"]),
    ((792.0, 1224.0), &["Tabloid", "Ledger", "ANSI B"]),
    ((419.53, 595.28), &["A5"]),
    ((595.28, 841.89), &["A4"]),
    ((841.89, 1190.55), &["A3"]),
    ((1190.55, 1683.78), &["A2"]),
    ((1683.78, 2383.94), &["A1"]),
    ((2383.94, 3370.39), &["A0"]),
    ((648.0, 864.0), &["ARCH A"]),
    ((864.0, 1296.0), &["ARCH B"]),
    ((1296.0, 1728.0), &["ARCH C"]),
    ((1728.0, 2592.0), &["ARCH D"]),
    ((2160.0, 3024.0), &["ARCH E1"]),
    ((2592.0, 3456.0), &["ARCH E"]),
    ((1224.0, 1584.0), &["ANSI C"]),
    ((1584.0, 2448.0), &["ANSI D"]),
    ((2448.0, 3168.0), &["ANSI E"]),
];

/// The usual names of a paper of this size (either way round, to half a point).
pub(crate) fn paper_names(width: f64, height: f64) -> &'static [&'static str] {
    let (w, h) = (width.min(height), width.max(height));
    NAMED_PAPERS.iter().find(|((pw, ph), _)| (pw - w).abs() <= 0.5 && (ph - h).abs() <= 0.5).map_or(&[], |(_, names)| names)
}

/// Whether a driver's paper name is `name`: it starts with it, ignoring case, and the name ends
/// there — either nothing follows ("arch d"), or a separator and the sheet's dimensions ("A4
/// 210 x 297 mm"). After a separator, dimensions are a digit: a word is a modifier, another
/// paper ("A4 Extra", "A4 (Extra)"), and anything joined to the name without a separator is
/// another paper too ("A4Extra", "ARCH E1" for "ARCH E").
pub(crate) fn names_paper(display: Option<&str>, name: &str) -> bool {
    let Some(display) = display else { return false };
    let Some(rest) = display.get(name.len()..) else { return false };
    if !display.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name)) {
        return false;
    }
    let after = rest.trim_start_matches(|c: char| !c.is_alphanumeric());
    match after.chars().next() {
        // The name ends here, or a separator introduces the sheet's dimensions.
        None => true,
        Some(c) if !c.is_alphabetic() => after.len() < rest.len(),
        // A word, directly after the name or after a separator, is a modifier: another paper.
        Some(_) => false,
    }
}

/// A driver paper offered for the job: its size in micrometres (as the driver lists it), its
/// display name, and whether its option is a Print Schema keyword (`psk:ISOA4`) rather than a
/// vendor's own.
#[derive(Clone)]
pub(crate) struct Paper<'a> {
    pub width: u32,
    pub height: u32,
    pub name: Option<&'a str>,
    pub keyword: bool,
}

/// The driver paper for a sheet of `width` × `height` points (either way round): within a
/// quarter of a millimetre, preferring the one named like the standard size, then a Print Schema
/// keyword, then the closest; on a tie the driver's own order. Its index in `papers`.
///
/// An entry the driver keeps only one side of (the other reads zero, a legacy host-based driver's
/// DEVMODE metric, storytold/craft-libs#7230) is a candidate of last resort (INV-4): only when no
/// full entry matched, only a Print Schema keyword entry, and only while its known side agrees
/// with the sheet, either way round. A single such entry is still refused when its own name is
/// known and contradicts the requested standard sheet (INV-4): a known conflicting name is
/// evidence against the choice, and failing closed is safer than a guess. Without a name there is
/// nothing contradicting, so the agreement alone is enough. Several such entries that all agree
/// (a Letter and a Legal option share a width) are told apart by name, as full candidates are:
/// the one named like the requested standard sheet wins, and when that leaves more than one, or
/// none, nothing is chosen — a guess here would lay the sheets out for the wrong paper.
pub(crate) fn matching_paper(papers: &[Paper<'_>], width: f64, height: f64) -> Option<usize> {
    let (w, h) = (micrometres(width.min(height))?, micrometres(width.max(height))?);
    let names = paper_names(width, height);
    let mut candidates: Vec<(usize, &Paper<'_>, u32)> = papers
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let (pw, ph) = (p.width.min(p.height), p.width.max(p.height));
            let off = pw.abs_diff(w).max(ph.abs_diff(h));
            // Added up only inside the tolerance: a side below zero reads as one near `u32::MAX`.
            (off <= PAPER_TOLERANCE).then(|| (i, p, pw.abs_diff(w) + ph.abs_diff(h)))
        })
        .collect();
    candidates.sort_by_key(|(_, p, off)| (!names.iter().any(|n| names_paper(p.name, n)), !p.keyword, *off));
    if let Some(index) = candidates.first().map(|(i, _, _)| *i) {
        return Some(index);
    }
    let agrees = |side: u32| side.abs_diff(w) <= PAPER_TOLERANCE || side.abs_diff(h) <= PAPER_TOLERANCE;
    let partials: Vec<usize> = papers
        .iter()
        .enumerate()
        .filter(|(_, p)| p.keyword && (p.width == 0) != (p.height == 0) && (p.width == 0 || agrees(p.width)) && (p.height == 0 || agrees(p.height)))
        .map(|(i, _)| i)
        .collect();
    match partials.as_slice() {
        [only] => {
            // INV-4: a known name that contradicts the requested standard sheet is evidence
            // against this single partial record — refuse it; without a name, the known side's
            // agreement is all the evidence there is, and the record stands.
            let contradicts = papers[*only].name.is_some_and(|name| !names.iter().any(|n| names_paper(Some(name), n)));
            (!contradicts).then_some(*only)
        }
        // Ambiguous by agreement alone: a partial named like the requested standard sheet wins.
        _ => {
            let named: Vec<usize> = partials.iter().copied().filter(|i| names.iter().any(|n| names_paper(papers[*i].name, n))).collect();
            match named.as_slice() {
                [only] => Some(*only),
                _ => None,
            }
        }
    }
}

/// The Print Schema keywords of the [`NAMED_PAPERS`] that have one, with the sides of the upright
/// sheet in micrometres.
const KEYWORD_PAPERS: &[(&str, u32, u32)] = &[
    ("NorthAmericaLetter", 215_900, 279_400),
    ("NorthAmericaLegal", 215_900, 355_600),
    ("NorthAmericaTabloid", 279_400, 431_800),
    ("ISOA5", 148_000, 210_000),
    ("ISOA4", 210_000, 297_000),
    ("ISOA3", 297_000, 420_000),
    ("ISOA2", 420_000, 594_000),
    ("ISOA1", 594_000, 841_000),
    ("ISOA0", 841_000, 1_189_000),
    ("NorthAmericaArchitectureASheet", 228_600, 304_800),
    ("NorthAmericaArchitectureBSheet", 304_800, 457_200),
    ("NorthAmericaArchitectureCSheet", 457_200, 609_600),
    ("NorthAmericaArchitectureDSheet", 609_600, 914_400),
    ("NorthAmericaArchitectureESheet", 914_400, 1_219_200),
    ("NorthAmericaCSheet", 431_800, 558_800),
    ("NorthAmericaDSheet", 558_800, 863_600),
    ("NorthAmericaESheet", 863_600, 1_117_600),
];

/// The standard size of each of `papers` that has only one side, by its index, in the orientation
/// the driver gives that side. `keyword` gives the Print Schema keyword of a paper whose other side
/// is missing or zero, and `None` for one whose side can't be read. Only a paper that a job on the
/// standard size would print on ([`matching_paper`]) is in the result: its keyword is one of
/// [`KEYWORD_PAPERS`], its known side and its name, if any, agree with that size, no paper with
/// both sides has it, and no second paper with one side fits as well.
pub(crate) fn completed_sizes<'k>(papers: &[Paper<'_>], keyword: impl Fn(usize) -> Option<&'k str>) -> Vec<(usize, (u32, u32))> {
    if !papers.iter().any(|paper| (paper.width == 0) != (paper.height == 0)) {
        return Vec::new();
    }
    KEYWORD_PAPERS
        .iter()
        .filter_map(|&(standard, short, long)| {
            let index = matching_paper(papers, points(short), points(long))?;
            // The lists in points give the size to a hundredth of a point ([`MediaOffer::paper`]).
            let rounded = |side: u32| (points(side) * 100.0).round() / 100.0;
            if matching_paper(papers, rounded(short), rounded(long)) != Some(index) {
                return None;
            }
            let paper = &papers[index];
            if (paper.width == 0) == (paper.height == 0) || keyword(index) != Some(standard) {
                return None;
            }
            let upright = if paper.height == 0 { paper.width.abs_diff(short) } else { paper.height.abs_diff(long) } <= PAPER_TOLERANCE;
            Some((index, if upright { (short, long) } else { (long, short) }))
        })
        .collect()
}

fn named(node: roxmltree::Node<'_, '_>, local: &str) -> bool {
    named_in(node, NS_PSK, local)
}

fn named_in(node: roxmltree::Node<'_, '_>, namespace: &str, local: &str) -> bool {
    node.attribute("name").is_some_and(|v| {
        let (prefix, name) = v.split_once(':').map_or((None, v), |(p, n)| (Some(p), n));
        name == local && node.lookup_namespace_uri(prefix) == Some(namespace)
    })
}

/// Read standard duplex options from the original XML: winprint's DOM loses the default
/// namespace of unprefixed QNames, so it cannot safely choose a duplex scope.
fn duplex_option(document: &roxmltree::Document<'_>, feature: &str, option: &str) -> bool {
    document
        .root_element()
        .children()
        .filter(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, feature))
        .flat_map(|n| n.children())
        .any(|n| n.has_tag_name((NS_PSF, "Option")) && named(n, option))
}

/// Prefer job scope when it offers the exact binding; an unspecified request emits neither.
pub(crate) fn document_duplex_only(xml: &str, duplex: Option<Duplex>) -> bool {
    let wanted = match duplex {
        None => return false,
        Some(Duplex::Off) => "OneSided",
        Some(Duplex::LongEdge) => "TwoSidedLongEdge",
        Some(Duplex::ShortEdge) => "TwoSidedShortEdge",
    };
    let Ok(document) = crate::xml::parse(xml) else { return false };
    !duplex_option(&document, "JobDuplexAllDocumentsContiguously", wanted) && duplex_option(&document, "DocumentDuplex", wanted)
}

/// Whether either duplex scope offers a supported standard binding; unreadable stays unknown.
pub(crate) fn two_sided(xml: &str) -> Option<bool> {
    let document = crate::xml::parse(xml).ok()?;
    Some(
        konica::supports_duplex(&document)
            || ["JobDuplexAllDocumentsContiguously", "DocumentDuplex"]
                .into_iter()
                .any(|feature| ["TwoSidedLongEdge", "TwoSidedShortEdge"].into_iter().any(|option| duplex_option(&document, feature, option))),
    )
}

/// The `Value` of the Print Schema element `element`: its own, or one a `ParameterRef` names
/// through the `ParameterInit` under the document's root that sets it (a driver may keep a paper
/// side or a resolution this way). `None` when the element has neither, or names a parameter the
/// ticket does not set.
fn resolved_value<'a>(document: &'a roxmltree::Document<'a>, element: roxmltree::Node<'a, 'a>) -> Option<roxmltree::Node<'a, 'a>> {
    let value = element.children().find(|v| v.has_tag_name((NS_PSF, "Value")) || v.has_tag_name((NS_PSF, "ParameterRef")))?;
    if value.has_tag_name((NS_PSF, "Value")) {
        return Some(value);
    }
    let parameter = expanded(value, value.attribute("name")?);
    document
        .root_element()
        .children()
        .filter(|p| p.has_tag_name((NS_PSF, "ParameterInit")))
        .find(|p| p.attribute("name").is_some_and(|name| expanded(*p, name) == parameter))?
        .children()
        .find(|v| v.has_tag_name((NS_PSF, "Value")))
}

/// The integer value of the Print Schema element under `node` with this keyword name, direct or
/// through a `ParameterRef` the ticket resolves ([`resolved_value`]).
fn integer(document: &roxmltree::Document<'_>, node: roxmltree::Node<'_, '_>, tag: &str, name: &str) -> Option<u32> {
    node.descendants()
        .find(|n| n.has_tag_name((NS_PSF, tag)) && named(*n, name))
        .and_then(|element| resolved_value(document, element))
        .and_then(|value| value.text())
        .and_then(|v| v.trim().parse::<u32>().ok())
}

/// Check the driver's validated ticket: it kept the orientation, added no scaling and has a
/// paper (when `paper` is given, that one, to a quarter of a millimetre). Returns the paper's
/// width and height in micrometres as the driver lists it. Only those schema fields are read:
/// some drivers return empty vendor parameters that a stricter parser would refuse.
///
/// A zero or unreadable side (`MediaSizeWidth` gone) is roll-like only while the request itself
/// names no sheet (INV-2): a legacy host-based driver keeps the paper metric in its DEVMODE
/// extension and reads back a zero side for a real sheet (HP LaserJet P1102, storytold/craft-libs#7230), so
/// with a sheet named the job falls back to the size the request asked for (INV-1,
/// fail-closed: every refusal here is before anything reaches the spooler). A side the driver
/// did report must agree with the sheet asked for, either way round (INV-3); both sides gone is
/// refused whatever the request names (INV-5). The fallback is logged (INV-7).
pub(crate) fn verify_ticket(xml: &str, paper: Option<(u32, u32)>, landscape: bool) -> Result<(u32, u32), Error> {
    let document = crate::xml::parse(xml).map_err(spool_error)?;
    let feature = |name: &str| document.root_element().children().find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, name));
    let media = feature("PageMediaSize").ok_or_else(|| spool_error("the printer's driver did not confirm the paper size; nothing was sent"))?;
    let width = integer(&document, media, "ScoredProperty", "MediaSizeWidth").filter(|w| *w > 0);
    let height = integer(&document, media, "ScoredProperty", "MediaSizeHeight").filter(|h| *h > 0);
    let without_a_size = spool_error("the printer's driver gave a paper without a size (a roll?); nothing was sent");
    let size = match (width, height, paper) {
        (Some(w), Some(h), _) => (w, h),
        (None, None, _) | (_, _, None) => return Err(without_a_size),
        (Some(reported), None, Some(wanted)) | (None, Some(reported), Some(wanted)) => {
            let (w, h) = wanted;
            // Either way round: the one side the driver did report against the sheet's width or height.
            let agrees = |other: u32| reported.abs_diff(other) <= PAPER_TOLERANCE;
            if !agrees(w) && !agrees(h) {
                return Err(spool_error("the printer's driver changed the paper size; nothing was sent (choose a paper size it has)"));
            }
            log::warn!("the printer's driver reported only {reported} µm of the paper; going on with the requested {w} × {h} µm");
            (w, h)
        }
    };
    if let Some((w, h)) = paper {
        let same = |a: (u32, u32), b: (u32, u32)| a.0.abs_diff(b.0) <= PAPER_TOLERANCE && a.1.abs_diff(b.1) <= PAPER_TOLERANCE;
        if !same(size, (w, h)) && !same(size, (h, w)) {
            return Err(spool_error("the printer's driver changed the paper size; nothing was sent (choose a paper size it has)"));
        }
    }
    let orientation = feature("PageOrientation").and_then(|f| f.children().find(|n| n.has_tag_name((NS_PSF, "Option"))));
    if !orientation.is_some_and(|n| named(n, if landscape { "Landscape" } else { "Portrait" })) {
        return Err(spool_error("the printer's driver changed the orientation; nothing was sent"));
    }
    if let Some(scaling) = feature("PageScaling") {
        // Microsoft's IPP class driver names its "None" in a namespace of its own.
        if !scaling.children().any(|n| n.has_tag_name((NS_PSF, "Option")) && n.attribute("name").and_then(|v| v.rsplit(':').next()) == Some("None")) {
            return Err(spool_error("the printer's driver would scale the sheets; nothing was sent"));
        }
    }
    Ok(size)
}

/// What a driver's PrintCapabilities offer for the options [`verify_job_options`] checks. A
/// field is `None` when the capabilities couldn't be read; that option is then checked strictly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Offered {
    /// Either standard duplex feature (`JobDuplexAllDocumentsContiguously` or `DocumentDuplex`) has an option.
    pub duplex: Option<bool>,
    /// The colour feature (`PageOutputColor`) has an option other than Monochrome and Grayscale.
    pub color: Option<bool>,
    /// The colour feature has the schema's `Color` option, the one an explicit colour request
    /// ([`OutputColor::Color`]) asks for. A vendor's own colour option doesn't count: a ticket
    /// can't ask for it by name.
    pub color_option: Option<bool>,
    /// The colour feature has a grey option (Monochrome or Grayscale). A driver without one may
    /// still have a vendor's own grey setting, which a ticket can't ask for by name.
    pub grey: Option<bool>,
    /// The collation feature (`DocumentCollate`) has a Collated option.
    pub collate: Option<bool>,
    /// The driver advertises copy order but applies both document and page multiplication.
    pub software_copies: bool,
    /// The most copies the driver prints of one job (the `MaxValue` of `JobCopiesAllDocuments`).
    pub most_copies: Option<u32>,
}

/// What these PrintCapabilities offer ([`Offered`]); all unknown when the document is not
/// PrintCapabilities.
pub(crate) fn offered(capabilities_xml: &str) -> Offered {
    let Ok(document) = crate::xml::parse(capabilities_xml) else { return Offered::default() };
    let root = document.root_element();
    if !root.has_tag_name((NS_PSF, "PrintCapabilities")) {
        return Offered::default();
    }
    let options = |name: &'static str| {
        root.children()
            .filter(move |n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, name))
            .flat_map(|f| f.children().filter(|n| n.has_tag_name((NS_PSF, "Option"))))
    };
    Offered {
        // The schema's two duplex features are alternatives; a driver offers one or the other.
        duplex: Some(konica::present(&document) || options("JobDuplexAllDocumentsContiguously").chain(options("DocumentDuplex")).next().is_some()),
        // A vendor's own option might be colour, so only the two schema keywords count as not.
        color: Some(options("PageOutputColor").any(|n| !named(n, "Monochrome") && !named(n, "Grayscale"))),
        grey: Some(options("PageOutputColor").any(|n| named(n, "Monochrome") || named(n, "Grayscale"))),
        color_option: Some(options("PageOutputColor").any(|n| named(n, "Color"))),
        collate: Some(options("DocumentCollate").any(|n| named(n, "Collated"))),
        software_copies: root.children().any(unreliable_copy_provider),
        most_copies: root
            .children()
            .find(|n| n.has_tag_name((NS_PSF, "ParameterDef")) && named(*n, "JobCopiesAllDocuments"))
            .and_then(|def| def.children().find(|n| n.has_tag_name((NS_PSF, "Property")) && named_in(*n, NS_PSF, "MaxValue")))
            .and_then(|most| resolved_value(&document, most)?.text()?.trim().parse().ok()),
    }
}

// Match the native provider's qualified DEVMODE profile, independent of the queue name,
// translated captions and provider version. This v3 PCL driver accepts both collation
// modes but repeats the pages and the document in either mode (storytold/craft-libs#4983).
fn unreliable_copy_provider(parameter: roxmltree::Node<'_, '_>) -> bool {
    const FAMILY: &str = "http://schemas.microsoft.com/windows/printing/oemdriverpt/KONICA_MINOLTA Universal PCL/";
    if !parameter.has_tag_name((NS_PSF, "ParameterDef")) {
        return false;
    }
    let Some((prefix, "PageDevmodeSnapshot")) = parameter.attribute("name").and_then(|name| name.split_once(':')) else { return false };
    let Some(version) = parameter.lookup_namespace_uri(Some(prefix)).and_then(|uri| uri.strip_prefix(FAMILY)).and_then(|rest| rest.strip_suffix('/'))
    else {
        return false;
    };
    let mut parts = version.split('.');
    parts.clone().count() == 4 && parts.all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Whether the job's copies are written as pages of a one-copy job, since the driver can't print
/// them itself: it dropped the copy count from its validated ticket `xml`, it prints fewer copies
/// than the job asks for, it multiplies them ([`Offered::software_copies`]), or it has no
/// collation or changed the requested collation and the job has more than one page to order.
#[cfg(any(test, windows))]
pub(crate) fn arranges_copies(xml: &str, job: &Job, pages: usize, offered: Offered) -> bool {
    let copies = job.copies.clamp(1, 999);
    let kept = || {
        crate::xml::parse(xml).is_ok_and(|document| {
            let root = document.root_element();
            let collate = root
                .children()
                .find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "DocumentCollate"))
                .and_then(|f| f.children().find(|n| n.has_tag_name((NS_PSF, "Option"))));
            integer(&document, root, "ParameterInit", "JobCopiesAllDocuments") == Some(copies)
                && (pages <= 1 || collate.is_some_and(|n| named(n, if job.collate { "Collated" } else { "Uncollated" })))
        })
    };
    copies > 1
        && (offered.software_copies
            || offered.most_copies.is_some_and(|most| copies > most)
            || (pages > 1 && offered.collate == Some(false))
            || !kept())
}

/// Whether a repeated job's one-copy ticket ([`crate::sheets::Repeat`]) prints on both sides;
/// `None` when the copies can't safely share one job: ambiguous duplex settings (the blank backs
/// would be guessed), several pages per sheet, binding (booklets and offset stacking included) or
/// stapling, which would treat every copy as one document.
#[cfg(any(test, windows))]
pub(crate) fn one_job_sides(xml: &str, require_duplex_option: bool) -> Option<bool> {
    let document = crate::xml::parse(xml).ok()?;
    let features = |names: &'static [&'static str]| {
        document.root_element().children().filter(move |n| n.has_tag_name((NS_PSF, "Feature")) && names.iter().any(|name| named(*n, name)))
    };
    fn option<'a, 'i>(feature: roxmltree::Node<'a, 'i>) -> Option<roxmltree::Node<'a, 'i>> {
        feature.children().find(|n| n.has_tag_name((NS_PSF, "Option")))
    }
    let mut sides = if konica::present(&document) { Some(konica::sides(&document)?) } else { None };
    for feature in features(&["JobDuplexAllDocumentsContiguously", "DocumentDuplex"]) {
        let current = match option(feature) {
            Some(o) if named(o, "OneSided") => false,
            Some(o) if named(o, "TwoSidedLongEdge") || named(o, "TwoSidedShortEdge") => true,
            _ => return None,
        };
        if sides.is_some_and(|s| s != current) {
            return None;
        }
        sides = Some(current);
    }
    if features(&["JobNUpAllDocumentsContiguously", "DocumentNUp"])
        .any(|f| integer(&document, f, "ScoredProperty", "PagesPerSheet").is_some_and(|n| n > 1))
    {
        return None;
    }
    if features(&["JobBindAllDocuments", "DocumentBinding", "JobStapleAllDocuments", "DocumentStaple"])
        .any(|f| !option(f).is_some_and(|o| named(o, "None")))
    {
        return None;
    }
    sides.or((!require_duplex_option).then_some(false))
}

/// Confirm explicit job options survived driver validation. Collation only changes output
/// when both the document and copy count exceed one. Without a duplex request the queue's
/// default applies; without a grayscale request the driver's own colour setting applies.
///
/// A driver that offers an option ([`Offered`]) and returned a ticket without the requested
/// value dropped it, and the job is refused. A driver without the feature is accepted where it
/// can only do what was asked: one-sided on a driver with no two-sided feature, grayscale on one
/// with no colour option. For a driver without collation control, Windows submission orders
/// the output itself and checks the ticket for a single copy. Other multi-page, multi-copy
/// tickets must preserve the requested order. An unknown offer (`None`) is checked strictly. Explicit
/// duplex must appear with the requested option in at least one of the job or document features;
/// if both appear, both must match. The exception is an explicit one-sided request when the
/// driver is known to have no duplex feature. Malformed XML and unretained options are errors.
pub(crate) fn verify_job_options(xml: &str, job: &Job, pages: usize, offered: Offered) -> Result<(), Error> {
    verify_job_options_for(xml, job, pages, offered, cfg!(feature = "pdf-rewrite"))
}

/// [`verify_job_options`] for a build that converts the pages when `rewrites` is set. Without
/// the rewrites a driver that drops a grayscale request is not a refusal: the job prints in colour
/// and [`unconverted_colour`] notes it.
pub(crate) fn verify_job_options_for(xml: &str, job: &Job, pages: usize, offered: Offered, rewrites: bool) -> Result<(), Error> {
    let document = crate::xml::parse(xml).map_err(spool_error)?;
    let root = document.root_element();
    let option = |name: &str| {
        root.children()
            .find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, name))
            .and_then(|f| f.children().find(|n| n.has_tag_name((NS_PSF, "Option"))))
    };
    let refused = |field: &str| spool_error(format!("the printer's driver did not retain the requested {field}; nothing was sent"));
    let copies = job.copies.clamp(1, 999);
    if integer(&document, root, "ParameterInit", "JobCopiesAllDocuments") != Some(copies) {
        return Err(refused("copy count"));
    }
    if copies > 1 && pages > 1 && !option("DocumentCollate").is_some_and(|n| named(n, if job.collate { "Collated" } else { "Uncollated" })) {
        return Err(refused("collation"));
    }
    if let Some(duplex) = job.duplex {
        let wanted = standard_binding(duplex);
        let vendor = konica::present(&document);
        let standard = [option("JobDuplexAllDocumentsContiguously"), option("DocumentDuplex")];
        let has_standard = standard.iter().any(Option::is_some);
        let simplex_only = !vendor && !has_standard && duplex == Duplex::Off && offered.duplex == Some(false);
        if (!simplex_only && !vendor && !has_standard)
            || standard.into_iter().flatten().any(|n| !named(n, wanted))
            || (vendor && !konica::retained(&document, duplex))
        {
            return Err(refused("simplex/duplex setting"));
        }
    }
    let monochrome_only = offered.color == Some(false);
    // Pages the caller has already made grey print grey whatever the driver does with colour, so
    // grey on the driver is best-effort: a driver with no grey option (Microsoft Print to PDF), or
    // only a vendor's own (storytold/pdfcraft#5806), still prints.
    // Without the `pdf-rewrite` feature the pages are not converted, so a driver that drops the
    // request prints in colour, noted by `grey_note`, rather than refusing the job.
    if rewrites && job.grayscale && !job.grey_pages && !monochrome_only && !gray_option_in(root) {
        return Err(refused("grayscale"));
    }
    if job.output_color() == Some(OutputColor::Color) && !option("PageOutputColor").is_some_and(|n| named(n, "Color")) {
        return Err(refused("colour setting"));
    }
    Ok(())
}

/// The dialog features whose option a driver may replace while it validates the job's ticket,
/// and the words an error names them with.
const CHOSEN_OPTIONS: [(&str, &str); 3] = [("PageMediaType", "media type"), ("PageResolution", "resolution"), ("PageOutputQuality", "print quality")];

/// A qualified name as its namespace and local name.
type Expanded = (Option<String>, String);

/// The namespace and local name of a QName attribute value of `node`.
fn expanded(node: roxmltree::Node<'_, '_>, value: &str) -> Expanded {
    let (prefix, local) = value.split_once(':').map_or((None, value), |(p, n)| (Some(p), n));
    (node.lookup_namespace_uri(prefix).map(str::to_string), local.to_string())
}

/// A unique, namespace-qualified PageMediaSize selected by the driver.
#[cfg(any(windows, test))]
pub(crate) fn selected_paper_form(xml: &str) -> Result<Option<(String, String)>, Error> {
    let document = crate::xml::parse(xml).map_err(spool_error)?;
    let mut features = document.root_element().children().filter(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, "PageMediaSize"));
    let Some(feature) = features.next().filter(|_| features.next().is_none()) else { return Ok(None) };
    let mut options = feature.children().filter(|node| node.has_tag_name((NS_PSF, "Option")));
    let selected = options.next().filter(|_| options.next().is_none()).and_then(|option| {
        let (namespace, name) = expanded(option, option.attribute("name")?);
        namespace.filter(|ns| !ns.is_empty() && !name.is_empty()).map(|ns| (ns, name))
    });
    Ok(selected)
}

/// A driver may accept a ticket while replacing its media option by another of the same size.
/// Compare expanded names so a change of prefix alone does not count as a replacement.
#[cfg(any(windows, test))]
pub(crate) fn verify_paper_form(xml: &str, namespace: &str, name: &str) -> Result<(), Error> {
    let kept = selected_paper_form(xml)?.is_some_and(|(ns, local)| ns == namespace && local == name);
    if kept {
        Ok(())
    } else {
        Err(spool_error("the printer's driver replaced the selected paper form; nothing was sent (refresh the printer's papers and choose again)"))
    }
}

/// The option of a feature: its name, when it has one, and the value of each scored property
/// that holds one or refers to a parameter the ticket sets (a resolution's `ResolutionX` and
/// `ResolutionY`), trimmed. A QName value (`xsi:type="xsd:QName"`) is kept as its namespace and
/// local name, an integer as its number, any other value as its text.
struct FeatureOption {
    name: Option<Expanded>,
    scored: Vec<(Expanded, Expanded)>,
}

/// The option of the Print Schema feature `feature` directly under the ticket's root; `None`
/// when the ticket has no such feature or the feature has no option.
fn feature_option(document: &roxmltree::Document<'_>, feature: &str) -> Option<FeatureOption> {
    let option = document
        .root_element()
        .children()
        .find(|n| n.has_tag_name((NS_PSF, "Feature")) && named(*n, feature))?
        .children()
        .find(|n| n.has_tag_name((NS_PSF, "Option")))?;
    let scored = option
        .children()
        .filter(|n| n.has_tag_name((NS_PSF, "ScoredProperty")))
        .filter_map(|n| {
            let value = resolved_value(document, n)?;
            let text = value.text()?.trim();
            let value = match text.parse::<i64>() {
                _ if is_qname_value(value) => expanded(value, text),
                Ok(number) => (None, number.to_string()),
                Err(_) => (None, text.to_string()),
            };
            Some((expanded(n, n.attribute("name")?), value))
        })
        .collect();
    Some(FeatureOption { name: option.attribute("name").map(|value| expanded(option, value)), scored })
}

/// Whether `validated` is the option `chosen` names: the same name when `chosen` has one, and
/// the same value for each of `chosen`'s scored properties.
fn keeps_option(chosen: &FeatureOption, validated: Option<&FeatureOption>) -> bool {
    validated.is_some_and(|validated| {
        chosen.name.as_ref().is_none_or(|name| validated.name.as_ref() == Some(name))
            && chosen.scored.iter().all(|property| validated.scored.contains(property))
    })
}

/// Check that the driver's validated ticket (`validated`) kept the media type, resolution and
/// print quality of the settings chosen in its dialog (`chosen`, the ticket [`driver_settings_xml`]
/// returned). A driver can replace one of them when it conflicts with the job's paper, and Windows
/// reports the replacement as a success. An option is compared by its name and by the values of
/// its scored properties, such as a resolution's dots per inch; names are compared by namespace
/// and local name, so a driver that spells its namespace with another prefix keeps them. A feature
/// whose option in `chosen` has neither a name nor a scored value is not checked.
pub(crate) fn verify_chosen_options(chosen: &str, validated: &str) -> Result<(), Error> {
    let chosen = roxmltree::Document::parse(chosen).map_err(spool_error)?;
    let validated = roxmltree::Document::parse(validated).map_err(spool_error)?;
    for (feature, words) in CHOSEN_OPTIONS {
        if let Some(wanted) = feature_option(&chosen, feature)
            && (wanted.name.is_some() || !wanted.scored.is_empty())
            && !keeps_option(&wanted, feature_option(&validated, feature).as_ref())
        {
            return Err(spool_error(format!(
                "the printer's driver replaced the {words} chosen in its dialog; nothing was sent (choose the settings again in its dialog)"
            )));
        }
    }
    Ok(())
}

/// XML Schema instance namespace (`xsi:type`).
const NS_XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
/// XML Schema datatypes namespace (`xsd:integer`, `xsd:QName`).
const NS_XSD: &str = "http://www.w3.org/2001/XMLSchema";
/// The namespace XML itself binds to the `xml` prefix.
const NS_XML: &str = "http://www.w3.org/XML/1998/namespace";

/// A PrintTicket that sets nothing. Merged and validated by a driver it comes back as the
/// driver's own default ticket, which spells the driver's vendor namespaces the way the driver does.
#[cfg(windows)]
pub(crate) fn empty_ticket() -> String {
    format!(r#"<psf:PrintTicket version="1" xmlns:psf="{NS_PSF}" xmlns:psk="{NS_PSK}" xmlns:xsi="{NS_XSI}" xmlns:xsd="{NS_XSD}"/>"#)
}

/// The (prefix, namespace) pairs the root element declares for namespaces other than the Print
/// Schema's: the driver's vendor namespaces.
fn vendor_prefixes(document: &roxmltree::Document<'_>) -> Vec<(String, String)> {
    document
        .root_element()
        .namespaces()
        .filter_map(|n| n.name().map(|prefix| (prefix.to_string(), n.uri().to_string())))
        .filter(|(_, uri)| ![NS_PSF, NS_PSK, NS_XSI, NS_XSD, NS_XML].contains(&uri.as_str()))
        .collect()
}

/// Whether every prefix in a `name` or `constrained` attribute or a QName value of the ticket is
/// declared: the XML parser does not check a prefix inside an attribute value.
fn prefixes_resolve(document: &roxmltree::Document<'_>) -> bool {
    let unresolved = |element: roxmltree::Node<'_, '_>, value: &str| {
        value.split_once(':').is_some_and(|(prefix, _)| element.lookup_namespace_uri(Some(prefix)).is_none())
    };
    !document.descendants().any(|node| {
        if node.is_element() {
            node.attributes().any(|a| a.namespace().is_none() && matches!(a.name(), "name" | "constrained") && unresolved(node, a.value()))
        } else {
            node.is_text() && node.parent().is_some_and(|p| is_qname_value(p) && node.text().is_some_and(|t| unresolved(p, t.trim())))
        }
    })
}

/// A `Value` whose text is a qualified name (`xsi:type="xsd:QName"`): its prefix is a namespace's.
fn is_qname_value(node: roxmltree::Node<'_, '_>) -> bool {
    node.attribute((NS_XSI, "type")).is_some_and(|t| t.rsplit(':').next() == Some("QName"))
}

/// The start of every `xmlns:prefix` declaration's prefix in the start tag that begins at
/// `start`, with the prefix.
fn declared_prefixes(xml: &str, start: usize) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut quote = None;
    let mut at = start;
    let mut previous = None;
    for c in xml.get(start..).unwrap_or_default().chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '>' => break,
            None => {}
        }
        if quote.is_none()
            && c == 'x'
            && previous.is_some_and(char::is_whitespace)
            && let Some(name) = xml.get(at..).and_then(|rest| rest.strip_prefix("xmlns:"))
        {
            let prefix: String = name.chars().take_while(|c| !c.is_whitespace() && *c != '=').collect();
            found.push((at + "xmlns:".len(), prefix));
        }
        previous = Some(c);
        at += c.len_utf8();
    }
    found
}

/// `ticket` with the driver's own prefix for each of the driver's vendor namespaces, where the
/// ticket spells one differently; `None` when nothing needs changing, or when it can't be done
/// safely (then the ticket stays as it is). `driver` is the driver's own ticket
/// ([`empty_ticket`] validated).
///
/// Windows' ticket merge names a vendor namespace with a prefix of its own (`ns0000`) as soon as the
/// merged ticket uses a name from it, such as the driver's own paper option from its capabilities.
/// The prefix means nothing in XML, but some drivers' print pipelines read it as text: the job is
/// accepted, then every page fails in the XPS print API (`0x80040003`, "No such interface
/// supported"). A Brother driver names its namespace `brpsk` and fails with `ns0000`. Only the
/// declarations and the vendor names in `name`/`constrained` attributes and QName values change.
/// A ticket is left as it is when it redeclares one of the prefixes below its root, or has an
/// element or attribute named in a namespace whose prefix would change.
pub(crate) fn respell(ticket: &str, driver: &str) -> Option<String> {
    let document = crate::xml::parse(ticket).ok()?;
    let own = vendor_prefixes(&crate::xml::parse(driver).ok()?);
    let declared = vendor_prefixes(&document);
    let renames: Vec<(&str, &str)> = declared
        .iter()
        .filter_map(|(old, uri)| own.iter().find(|(_, u)| u == uri).map(|(new, _)| (old.as_str(), new.as_str())))
        .filter(|(old, new)| old != new)
        .collect();
    if renames.is_empty() {
        return None;
    }
    let renamed = |old: &str| renames.iter().find(|(o, _)| *o == old).map(|(_, new)| *new);
    // Each prefix must still name one namespace; a swap of two (ns0000 and ns0001) is fine.
    let mut after: Vec<&str> = document.root_element().namespaces().filter_map(|n| n.name()).map(|p| renamed(p).unwrap_or(p)).collect();
    let declared_count = after.len();
    after.sort_unstable();
    after.dedup();
    if after.len() != declared_count {
        return None;
    }
    // Only the root's declarations are rewritten: an element below it that declares either prefix
    // again would make a name mean something else once the prefixes change.
    let touched = |prefix: &str| renames.iter().any(|(old, new)| prefix == *old || prefix == *new);
    let redeclared = document
        .descendants()
        .filter(|n| n.is_element() && *n != document.root_element())
        .any(|n| declared_prefixes(ticket, n.range().start).iter().any(|(_, prefix)| touched(prefix)));
    if redeclared {
        return None;
    }
    // Changing the root's declarations moves every name written with one of these prefixes, and only
    // the `name`/`constrained` values and QName values are rewritten to follow. An element or attribute
    // name (`<ns0000:Feature/>`, `ns0000:flag="1"`) would not follow: it would be left with an undeclared
    // prefix, or, when two namespaces trade prefixes, quietly resolve to the other namespace. Names
    // in a namespace whose prefix stays as it is are not affected.
    let moved: Vec<&str> = document.root_element().namespaces().filter(|n| n.name().is_some_and(touched)).map(|n| n.uri()).collect();
    let names_moved = document.descendants().filter(|n| n.is_element()).any(|n| {
        n.tag_name().namespace().is_some_and(|uri| moved.contains(&uri))
            || n.attributes().any(|a| a.namespace().is_some_and(|uri| moved.contains(&uri)))
    });
    if names_moved {
        return None;
    }
    let respelled = |at: usize| {
        let rest = ticket.get(at..)?;
        renames.iter().find(|(old, _)| rest.strip_prefix(old).is_some_and(|r| r.starts_with(':'))).map(|(old, new)| (at, at + old.len(), *new))
    };
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for (at, prefix) in declared_prefixes(ticket, document.root_element().range().start) {
        if let Some(new) = renamed(&prefix) {
            edits.push((at, at + prefix.len(), new));
        }
    }
    for node in document.descendants() {
        if node.is_element() {
            for a in
                node.attributes().filter(|a| (a.namespace().is_none() && matches!(a.name(), "name" | "constrained")) || a.namespace() == Some(NS_XSI))
            {
                edits.extend(value_start(ticket, a.range()).and_then(respelled));
            }
        } else if node.is_text() && node.parent().is_some_and(is_qname_value) {
            // A pretty-printed ticket puts whitespace before the value; the prefix starts after it.
            let start = node.range().start;
            let lead = ticket.get(start..).map_or(0, |t| t.len() - t.trim_start().len());
            edits.extend(respelled(start + lead));
        }
    }
    edits.sort_unstable_by_key(|(start, ..)| *start);
    let mut out = String::with_capacity(ticket.len());
    let mut copied = 0;
    for (start, end, new) in edits {
        out.push_str(ticket.get(copied..start)?);
        out.push_str(new);
        copied = end;
    }
    out.push_str(ticket.get(copied..)?);
    // A last check on the result: it must parse, declare each namespace under the prefix wanted and
    // resolve every prefix.
    let check = crate::xml::parse(&out).ok()?;
    let mut now = vendor_prefixes(&check);
    let mut wanted: Vec<(String, String)> = declared.iter().map(|(old, uri)| (renamed(old).unwrap_or(old).to_string(), uri.clone())).collect();
    now.sort_unstable();
    wanted.sort_unstable();
    (now == wanted && prefixes_resolve(&check)).then_some(out)
}

/// Where the value of the attribute spanning `attribute` starts: past the quote after its `=`.
/// Not `range_value`, which roxmltree derives from a name length kept in 16 bits and a count of
/// spaces around the `=` kept in 8, so it points elsewhere past a 64 KiB name or 255 spaces.
fn value_start(xml: &str, attribute: std::ops::Range<usize>) -> Option<usize> {
    let text = xml.get(attribute.clone())?;
    let equals = text.find('=')?;
    let quote = text.get(equals..)?.find(['"', '\''])?;
    Some(attribute.start + equals + quote + 1)
}
/// The driver-reported printable rectangle and sheet dimensions, in micrometres.
pub(crate) struct ImageableMetrics {
    pub(crate) size: (u32, u32),
    pub(crate) origin: (u32, u32),
    pub(crate) extent: (u32, u32),
}

pub(crate) fn imageable_metrics(capabilities_xml: &str) -> Option<ImageableMetrics> {
    let document = crate::xml::parse(capabilities_xml).ok()?;
    let imageable = document.root_element().children().find(|n| n.has_tag_name((NS_PSF, "Property")) && named(*n, "PageImageableSize"))?;
    let width = integer(&document, imageable, "Property", "ImageableSizeWidth")?;
    let height = integer(&document, imageable, "Property", "ImageableSizeHeight")?;
    let area = imageable.children().find(|n| n.has_tag_name((NS_PSF, "Property")) && named(*n, "ImageableArea"))?;
    let (x, y) = (integer(&document, area, "Property", "OriginWidth")?, integer(&document, area, "Property", "OriginHeight")?);
    let (w, h) = (integer(&document, area, "Property", "ExtentWidth")?, integer(&document, area, "Property", "ExtentHeight")?);
    Some(ImageableMetrics { size: (width, height), origin: (x, y), extent: (w, h) })
}

/// Largest unprintable edge of the job's paper, so centred content clears all four.
#[cfg(windows)]
pub(crate) fn imageable_margin(capabilities_xml: &str) -> Option<u32> {
    let ImageableMetrics { size: (width, height), origin: (x, y), extent: (w, h) } = imageable_metrics(capabilities_xml)?;
    let right = width.checked_sub(x)?.checked_sub(w)?;
    let bottom = height.checked_sub(y)?.checked_sub(h)?;
    Some(x.max(y).max(right).max(bottom))
}

/// The job file's name, which the spooler shows as the document's: the title, with anything that
/// could leave the folder replaced and Windows' device names (`CON`, `LPT1`) avoided.
#[cfg(windows)]
pub(crate) fn job_filename(title: &str) -> String {
    let stem = title.strip_suffix(".pdf").or_else(|| title.strip_suffix(".PDF")).unwrap_or(title);
    let safe: String =
        stem.chars().take(100).map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '(' | ')') { c } else { '_' }).collect();
    // Windows drops trailing dots and spaces from a name.
    let safe = safe.trim_end_matches(['.', ' ']).trim_start();
    let device = safe.split('.').next().map(str::trim_end).is_some_and(|base| {
        let base = base.to_ascii_uppercase();
        ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
            || ((base.starts_with("COM") || base.starts_with("LPT")) && base.len() == 4 && base.ends_with(|c: char| c.is_ascii_digit()))
    });
    match (safe.is_empty(), device) {
        (true, _) => "Print.pdf".into(),
        (false, true) => format!("_{safe}.pdf"),
        (false, false) => format!("{safe}.pdf"),
    }
}

#[cfg(test)]
pub(crate) mod tests;
