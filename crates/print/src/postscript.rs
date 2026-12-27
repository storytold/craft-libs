//! Jobs in PostScript for printers that read it.
//!
//! [`submit`] passes the caller's PostScript to the printer as it is, so a named ink in it, such as a `CutContour`
//! separation or a spot color, reaches the printer under its name. A PDF sent with [`crate::submit`] is drawn on
//! Windows, and a drawn page has process colors only.
//!
//! [`is_postscript`] tells whether a printer takes such a job. [`prefetch`] asks that for the printers of a print
//! dialog ahead of time, and [`resolve`] names the default printer, so that the question and the job go to the same one.
//!
//! Only the Windows spooler is supported. On other systems [`is_postscript`] answers `Some(false)` and [`submit`] fails.

#[cfg(windows)]
use std::sync::{Arc, LazyLock};
#[cfg(windows)]
use std::time::Duration;

use crate::Error;
#[cfg(windows)]
use crate::lookups::Lookups;

/// How long the answer about a printer is used without asking the spooler again. Another driver can be chosen for a
/// printer while it keeps its name.
#[cfg(windows)]
const FRESH: Duration = Duration::from_secs(5 * 60);

/// How long a caller waits for the spooler, and how long a lookup runs before a new one replaces it.
#[cfg(windows)]
const WAIT: Duration = Duration::from_secs(15);

/// Whether each printer takes PostScript.
#[cfg(windows)]
static PRINTERS: LazyLock<Arc<Lookups<bool>>> = LazyLock::new(|| Arc::new(Lookups::new(FRESH, WAIT)));

/// Windows compares printer names without regard to case.
#[cfg(windows)]
fn printer_key(printer: &str) -> String {
    printer.to_lowercase()
}

/// The name of the default printer, under an empty key. It is asked for each time, since the user can change it.
#[cfg(windows)]
static DEFAULT: LazyLock<Arc<Lookups<String>>> = LazyLock::new(|| Arc::new(Lookups::new(Duration::ZERO, WAIT)));

/// The name `printer`, or the name of the default printer for `None`. Use the returned name for both
/// [`is_postscript`] and [`submit`] to keep both calls on the same printer.
///
/// Returns `None` when there is no default printer, or when the spooler does not name it within 15 seconds. Do not
/// send the job in that case. Passing `None` to [`submit`] would look up the default printer again. The spooler is
/// asked on a worker thread. On systems other than Windows the result is `printer`.
pub fn resolve(printer: Option<&str>) -> Option<String> {
    #[cfg(windows)]
    if printer.is_none() {
        return DEFAULT.get("", WAIT, crate::windows::default_printer);
    }
    printer.map(str::to_owned)
}

/// Whether `printer`, or the default printer for `None`, takes PostScript: its driver is the Windows PostScript driver
/// (`PSCRIPT5.DLL`) or has a PPD file.
///
/// Returns `None` when that is not known: the printer or its driver can't be read, the driver is not installed on this
/// computer, or the spooler does not answer within 15 seconds. A caller whose job needs its named inks must not send a
/// PDF then, since the printer would print the cut line.
///
/// The spooler is asked on a worker thread. An answer is used again for 5 minutes. With `None` the call can wait twice
/// as long, since the default printer's name is looked up first. On systems other than Windows the answer is
/// `Some(false)`.
pub fn is_postscript(printer: Option<&str>) -> Option<bool> {
    #[cfg(windows)]
    {
        let printer = resolve(printer)?;
        PRINTERS.get(&printer_key(&printer), WAIT, move || ask(&printer))
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        Some(false)
    }
}

/// Asks on worker threads whether each of `printers` takes PostScript, for [`is_postscript`] and [`cached`] to find the
/// answers. It returns at once, and a printer that is slow to answer does not hold up the others. A printer that is
/// being asked is asked again only if the spooler has not answered for 15 seconds and fewer than four lookups for
/// that printer are running. Does nothing on systems other than Windows.
pub fn prefetch(printers: &[String]) {
    #[cfg(windows)]
    for printer in printers {
        let name = printer.clone();
        PRINTERS.refresh(&printer_key(printer), move || ask(&name));
    }
    #[cfg(not(windows))]
    let _ = printers;
}

/// The answer of [`is_postscript`] when it is at hand, without asking the spooler. `None` when `printer` has no answer
/// from the last 5 minutes, when the last answer was "not known", and for the default printer (`None`), which
/// [`resolve`] names. On systems other than Windows the answer is `Some(false)`.
pub fn cached(printer: Option<&str>) -> Option<bool> {
    #[cfg(windows)]
    {
        PRINTERS.cached(&printer_key(printer?))
    }
    #[cfg(not(windows))]
    {
        let _ = printer;
        Some(false)
    }
}

/// Sends the PostScript program `ps` to `printer`, or to the default printer for `None`, as one job called `title`, and
/// returns a message with the spooler's number for the job. A blank title becomes "Print".
///
/// The bytes are not checked or changed. Ask [`is_postscript`] first to find out whether the printer takes the job.
/// Copies, paper, tray and duplex come from the program, and settings chosen for the driver do not apply.
/// The call returns once the spooler has the whole job, so make it on a worker thread.
///
/// Fails when `ps` is empty, when there is no default printer, when the printer's driver does not take PostScript or is
/// not installed on this computer, and when the spooler refuses the job. If a job fails after it starts, the spooler
/// is asked to delete it.
/// The error tells when deletion failed. A printer set to print directly may already have printed part of the job.
/// Always fails on systems other than Windows.
pub fn submit(printer: Option<&str>, title: &str, ps: &[u8]) -> Result<String, Error> {
    if ps.is_empty() {
        return Err(Error::Spool("PostScript print: the job has no data".into()));
    }
    #[cfg(windows)]
    {
        use craft_win32::spooler::{RawPrintError, print_raw};
        let Some(printer) = printer.map(str::to_owned).or_else(crate::windows::default_printer) else {
            return Err(Error::Spool("PostScript print: there is no default printer".into()));
        };
        if ask(&printer) == Some(false) {
            return Err(Error::Spool(format!("PostScript print: the job was not sent: the driver of {printer} does not take PostScript")));
        }
        let title = if title.trim().is_empty() { "Print" } else { title };
        match print_raw(&printer, title, ps) {
            Ok(job) => Ok(format!("PostScript job {job}")),
            Err(RawPrintError::Refused(error)) => Err(Error::Spool(format!("PostScript print: the job was not sent: {error}"))),
            Err(RawPrintError::Failed { job, error, deleted: true }) => Err(Error::Spool(format!(
                "PostScript print: job {job} failed: {error} (a printer that prints directly may have printed a part of it)"
            ))),
            Err(RawPrintError::Failed { job, error, deleted: false }) => Err(Error::Spool(format!(
                "PostScript print: job {job} failed and could not be deleted: {error} (check the printer's queue before you print again)"
            ))),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (printer, title);
        Err(Error::Spool("PostScript printing is only available on Windows".into()))
    }
}

/// Asks the spooler whether `printer` takes PostScript. `None` when its driver can't be read.
#[cfg(windows)]
fn ask(printer: &str) -> Option<bool> {
    match craft_win32::spooler::driver(printer) {
        Ok(driver) => driver.map(|driver| takes_postscript(&driver.file, &driver.data_file)),
        Err(error) => {
            log::debug!("printing: the driver of {printer} can't be read: {error}");
            None
        }
    }
}

/// Whether a driver with these two files takes PostScript. Only the file names count: the folder of another driver can
/// have `PSCRIPT` in its name.
#[cfg(any(test, windows))]
fn takes_postscript(driver_file: &str, data_file: &str) -> bool {
    let name = |path: &str| path.rsplit(['\\', '/']).next().unwrap_or(path).to_ascii_lowercase();
    name(driver_file) == "pscript5.dll" || name(data_file).ends_with(".ppd")
}

#[cfg(test)]
pub(crate) mod tests;
