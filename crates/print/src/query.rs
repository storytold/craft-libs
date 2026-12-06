//! Queue names and selected-printer metadata. Windows queries run in bounded helper
//! processes. Call `crate::helper_main()` before initializing a Windows host and call these
//! functions through the host's background jobs.

use std::sync::atomic::AtomicBool;

/// Paper dimensions in points.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PaperSize {
    /// Width in points.
    pub width_pt: f64,
    /// Height in points.
    pub height_pt: f64,
}

/// One paper offered by the driver.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Paper {
    /// The driver's paper name.
    pub name: String,
    /// The paper's dimensions.
    pub size: PaperSize,
}

/// Advisory metadata for one printer. Unknown fields do not assert lack of support.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Capabilities {
    /// Whether the driver supports an explicit two-sided request, when known.
    pub two_sided: Option<bool>,
    /// The driver's supported papers, empty when unavailable.
    pub papers: Vec<Paper>,
    /// The configured default paper's dimensions, when available.
    pub default_paper: Option<PaperSize>,
}

/// Names and default selection without querying every driver. A failed Windows helper
/// returns an error, independently of a successful discovery with no queues.
pub fn printers() -> Result<Vec<crate::Printer>, crate::Error> {
    #[cfg(windows)]
    {
        crate::windows_query::printers().map_err(|error| crate::Error::Spool(error.to_string()))
    }
    #[cfg(not(windows))]
    {
        Ok(crate::printer_queues())
    }
}

/// Read only the selected printer's metadata, with cancellation and a deadline on Windows.
/// Returns `None` on failure or on platforms without this metadata API.
pub fn capabilities(printer: &str, cancelled: &AtomicBool) -> Option<Capabilities> {
    #[cfg(windows)]
    {
        crate::windows_query::capabilities(printer, cancelled)
    }
    #[cfg(not(windows))]
    {
        let _ = (printer, cancelled);
        None
    }
}
