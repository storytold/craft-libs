//! Paper geometry from the Windows PrintTicket provider, with the size-matching policy the
//! exact-size Windows spooler uses. Adapted from storytold/cadcraft#2171.

/// Paper sizes this close in micrometres denote the same physical sheet.
pub(crate) const PAPER_TOLERANCE: u32 = 250;

/// The paper options for one Windows printer, in driver order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WindowsPaperCatalog {
    /// The option key of the queue's default paper, if the driver returned one.
    pub default_key: Option<String>,
    /// Finite sheets reported by the driver.
    pub papers: Vec<WindowsPaper>,
}

/// A finite paper size offered by a Windows driver.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowsPaper {
    /// The local part of the Print Schema option name (for example `ISOA4`).
    pub key: String,
    /// The driver's display name, or the option key if the display name is absent.
    pub name: String,
    /// Sheet width in micrometres, in the driver's orientation.
    pub width: u32,
    /// Sheet height in micrometres, in the driver's orientation.
    pub height: u32,
    /// Unprintable margins in millimetres, ordered left, bottom, right, top.
    /// `None` if the printable area could not be read for this paper.
    pub margins: Option<[f64; 4]>,
}

/// One paper size a Windows driver lists ([`windows_paper_sizes`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WindowsPaperSize {
    /// The local part of the Print Schema option name (for example `ISOA4`), at most 256
    /// characters; empty when the driver names no option.
    pub key: String,
    /// The driver's display name, else the key, else the size in points; at most 256 characters.
    pub name: String,
    /// Sheet width in micrometres, in the driver's orientation.
    pub width: u32,
    /// Sheet height in micrometres, in the driver's orientation.
    pub height: u32,
    /// Whether this is a custom size of the driver's, whose sides are settings. It has the size of
    /// the paper in the user's default settings (Printing Preferences, or the printer's defaults
    /// when Windows gives none for the user): the size set there for this paper, or the size of
    /// another paper when the settings choose that one.
    pub custom: bool,
}

impl WindowsPaper {
    /// Whether the Windows spooler's size tolerance admits both papers for the same sheet.
    pub fn same_size(&self, other: &Self) -> bool {
        let sides = |p: &Self| (p.width.min(p.height), p.width.max(p.height));
        sizes_match(sides(self), sides(other))
    }

    /// Unprintable margins in millimetres (left, bottom, right, top), allowing for every
    /// option of this size the Windows spooler might select. An unknown option uses at least
    /// 6.35 mm and at least the widest known margin for each edge across the catalog.
    pub fn conservative_margins(&self, papers: &[Self]) -> [f64; 4] {
        let measured = |paper: &Self| -> Option<[f64; 4]> {
            let margins = paper.margins?;
            if (self.width > self.height) == (paper.width > paper.height) { Some(margins) } else { Some(quarter_turn_margins(margins)) }
        };
        let unknown = papers.iter().filter_map(measured).fold([6.35; 4], max_edges);
        papers
            .iter()
            .filter(|paper| self.same_size(paper))
            .map(|paper| measured(paper).unwrap_or(unknown))
            .fold(self.margins.unwrap_or(unknown), max_edges)
    }
}

fn max_edges(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn quarter_turn_margins([left, bottom, right, top]: [f64; 4]) -> [f64; 4] {
    // A media option can be installed in either turned orientation. Use the larger margin
    // from each pair of edges when the driver's orientation differs.
    let sideways = bottom.max(top);
    let upright = left.max(right);
    [sideways, upright, sideways, upright]
}

fn sizes_match(a: (u32, u32), b: (u32, u32)) -> bool {
    a.0.abs_diff(b.0) <= PAPER_TOLERANCE && a.1.abs_diff(b.1) <= PAPER_TOLERANCE
}

/// Unprintable margins from a driver's paper size and printable rectangle, given in
/// micrometres with origin at the top left. The result is millimetres (left, bottom,
/// right, top). An empty rectangle or one outside the sheet has no usable margins.
pub fn margins_from_imageable_mm(size: (u32, u32), origin: (u32, u32), extent: (u32, u32)) -> Option<[f64; 4]> {
    if extent.0 == 0 || extent.1 == 0 {
        return None;
    }
    let right = size.0.checked_sub(origin.0)?.checked_sub(extent.0)?;
    let bottom = size.1.checked_sub(origin.1)?.checked_sub(extent.1)?;
    Some([origin.0, bottom, right, origin.1].map(|um| f64::from(um) / 1000.0))
}

/// The PageOrientation a job asks for: Landscape only when the sheet's shape differs from the
/// paper as the driver lists it (`listed`, width × height in micrometres). Papers are usually
/// listed portrait, but label stock is often listed wider than tall; a wide sheet on it prints
/// Portrait, as listed, and Landscape would turn it a quarter and clip it. A paper with a side
/// unknown, or a paper or `sheet` (points) square within the paper tolerance, leaves the sheet's
/// own shape (`sheet_landscape`) to decide.
#[cfg(any(test, windows))]
pub(crate) fn ticket_landscape(sheet: (f64, f64), sheet_landscape: bool, listed: Option<(u32, u32)>) -> bool {
    let square = (sheet.0 - sheet.1).abs() * 25_400.0 / 72.0 <= f64::from(PAPER_TOLERANCE);
    match listed {
        Some((w, h)) if !square && w > 0 && h > 0 && w > h.saturating_add(PAPER_TOLERANCE) => !sheet_landscape,
        _ => sheet_landscape,
    }
}

#[cfg(any(test, windows))]
pub(crate) fn reported_margins(requested: (u32, u32), reported: (u32, u32), origin: (u32, u32), extent: (u32, u32)) -> Option<[f64; 4]> {
    if sizes_match(requested, reported) {
        return margins_from_imageable_mm(requested, origin, extent);
    }
    if sizes_match(requested, (reported.1, reported.0)) {
        return margins_from_imageable_mm((requested.1, requested.0), origin, extent).map(quarter_turn_margins);
    }
    None
}

#[cfg(any(test, windows))]
pub(crate) fn exact_margins(sheet: (u32, u32), reported: (u32, u32), origin: (u32, u32), extent: (u32, u32)) -> Option<[f64; 4]> {
    if !sizes_match(sheet, reported) {
        return None;
    }
    margins_from_imageable_mm(reported, origin, extent)
}

impl crate::WindowsPaperForm {
    /// Measure this exact form using the job's printer, orientation and accepted driver Properties.
    /// The sheet dimensions are in points in output orientation. Returns millimetres in left,
    /// bottom, right, top order, or None if the driver cannot confirm the form and feed axes.
    /// This performs synchronous discovery, creates no spool job and belongs on a worker thread.
    pub fn exact_margins_mm(&self, job: &crate::Job, sheet: (f64, f64)) -> Option<[f64; 4]> {
        #[cfg(windows)]
        return crate::windows::exact_form_margins(self, job, sheet);
        #[cfg(not(windows))]
        {
            let _ = (job, sheet);
            None
        }
    }
}

/// Find the exact form saved in a queue’s default or accepted driver settings. Pass the
/// choices already returned by [`crate::windows_paper_choices`]. Run this on a worker.
/// Missing or ambiguous identities and choices belonging to another queue return None.
pub fn windows_form_for_settings<'a>(
    settings: &crate::DriverSettings,
    choices: &'a [crate::WindowsPaperChoice],
) -> Option<&'a crate::WindowsPaperForm> {
    #[cfg(windows)]
    {
        let (namespace, name) = crate::windows::form_from_driver_settings(settings)?;
        let mut matches = choices
            .iter()
            .filter_map(|row| row.form.as_ref())
            .filter(|form| form.printer() == settings.printer() && form.namespace == namespace && form.name == name);
        matches.next().filter(|_| matches.next().is_none())
    }
    #[cfg(not(windows))]
    {
        let _ = (settings, choices);
        None
    }
}

/// Read the default key, sheets and available printable margins for one Windows queue.
/// The driver is asked about at most 256 sheets, and about the margins of the first 64.
/// This is synchronous. Call it off the UI thread, since a driver can hold the query.
/// Returns `None` on other platforms or when the queue or its capabilities are unavailable.
pub fn windows_paper_catalog(printer: &str) -> Option<WindowsPaperCatalog> {
    #[cfg(windows)]
    {
        crate::windows::paper_catalog(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        None
    }
}

/// List the paper sizes of one Windows queue's driver, in the driver's order and with repeats:
/// sides under 1 inch are included, and no margins are read. A custom size
/// ([`WindowsPaperSize::custom`]) has the size the user's default settings give, so it takes a
/// second query of the driver; it is left out when the driver gives no usable size for those
/// settings. A roll, which fixes one side, is left out when the settings' paper does not have that
/// side. Left out as well are papers with a side that is missing, zero, negative or over 200
/// inches, and papers past the first 1024.
/// This is synchronous. Call it off the UI thread, since a driver can hold the query.
/// Returns `None` on other platforms or when the queue or its capabilities are unavailable, and an
/// empty list when the driver lists no paper or every one is left out.
pub fn windows_paper_sizes(printer: &str) -> Option<Vec<WindowsPaperSize>> {
    #[cfg(windows)]
    {
        crate::windows::paper_sizes(printer)
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        None
    }
}

#[cfg(test)]
pub(crate) mod tests;
