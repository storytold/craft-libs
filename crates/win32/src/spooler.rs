//! The print spooler: the driver of a printer, and a job of bytes passed to the printer as they are.

use std::ffi::c_void;
use std::io;
use std::ptr::null;

use windows_sys::Win32::Graphics::Printing::{
    AbortPrinter, ClosePrinter, DOC_INFO_1W, DRIVER_INFO_8W, EndDocPrinter, EndPagePrinter, EnumPrinterDriversW, GetPrinterW, OpenPrinterW,
    PRINTER_DRIVER_XPS, PRINTER_HANDLE, PRINTER_INFO_2W, StartDocPrinterW, StartPagePrinter, WritePrinter,
};
use windows_sys::core::BOOL;

mod protocol;

/// What the spooler tells about a printer's driver.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Driver {
    /// The path of the driver file (`pDriverPath`).
    pub file: String,
    /// The path of the driver's data file (`pDataFile`), a PPD for a PostScript printer. Empty when it has none.
    pub data_file: String,
    /// Whether the driver is an XPSDrv or v4 driver (`PRINTER_DRIVER_XPS`).
    pub xps: bool,
}

/// Why [`print_raw`] failed.
#[derive(Debug)]
pub enum RawPrintError {
    /// No job started.
    Refused(io::Error),
    /// The job failed after it started. A printer that prints directly may have printed part of it even if it was deleted.
    Failed {
        /// The spooler's number for the job.
        job: u32,
        /// The first failure.
        error: io::Error,
        /// Whether the spooler accepted the request to delete the job (`AbortPrinter`).
        /// The request has no effect on a printer that prints directly. If false, part of the job may still be in the queue.
        deleted: bool,
    },
}

/// The installed driver of the printer named `printer`, or `None` when this computer has no driver of that name.
/// The highest version is used when several are installed. A network printer can hold the call while its server
/// does not answer.
pub fn driver(printer: &str) -> io::Result<Option<Driver>> {
    Printer::open(&wide(printer)?)?.driver()
}

/// Sends `data` to the printer named `printer` as one job called `title`, and returns the job's number. The driver
/// doesn't draw or convert the data, so it must be in a language the printer reads. An XPSDrv or v4 driver gets it with
/// the data type `XPS_PASS`, and every other driver with `RAW`:
/// <https://learn.microsoft.com/en-us/previous-versions/troubleshoot/windows/win32/v4-print-driver-raw-mode-pcl-postscript>.
/// A null character in `title` becomes a space. Empty data is refused with `InvalidInput` before the printer is opened.
/// `accepts` checks the driver before the job starts. Returning `false` refuses the job with `Unsupported`.
/// The call returns once the spooler has all of the data, and a slow printer or server can hold it.
pub fn print_raw(printer: &str, title: &str, data: &[u8], accepts: impl FnOnce(&Driver) -> bool) -> Result<u32, RawPrintError> {
    if data.is_empty() {
        return Err(RawPrintError::Refused(io::Error::new(io::ErrorKind::InvalidInput, "the job has no data")));
    }
    let (printer, job) = start(printer, title, accepts).map_err(RawPrintError::Refused)?;
    match protocol::send(&mut RawDocument(&printer), data) {
        Ok(()) => Ok(job),
        Err(protocol::Failure { error, aborted }) => Err(RawPrintError::Failed { job, error, deleted: aborted }),
    }
}

/// The data type for passing bytes through the driver.
fn data_type(driver: &Driver) -> &'static str {
    if driver.xps { "XPS_PASS" } else { "RAW" }
}

/// Opens `printer` and starts a document on it.
fn start(printer: &str, title: &str, accepts: impl FnOnce(&Driver) -> bool) -> io::Result<(Printer, u32)> {
    let printer = Printer::open(&wide(printer)?)?;
    let driver = printer.driver()?.ok_or_else(|| io::Error::other("the printer's driver is not installed on this computer"))?;
    if !accepts(&driver) {
        return Err(io::Error::new(io::ErrorKind::Unsupported, "the printer's driver does not take the job"));
    }
    let mut title = wide(&title.replace('\0', " "))?;
    let mut data_type = wide(data_type(&driver))?;
    let document = DOC_INFO_1W { pDocName: title.as_mut_ptr(), pOutputFile: std::ptr::null_mut(), pDatatype: data_type.as_mut_ptr() };
    // SAFETY: the handle is open, and `document` is a level 1 structure whose two strings end in a null and live
    // through the call.
    let job = unsafe { StartDocPrinterW(printer.0, 1, &document) };
    if job == 0 { Err(io::Error::last_os_error()) } else { Ok((printer, job)) }
}

/// An open printer. Dropping it closes the handle.
struct Printer(PRINTER_HANDLE);

impl Drop for Printer {
    fn drop(&mut self) {
        // SAFETY: `self.0` is an open handle that only this value owns, closed once here.
        unsafe { ClosePrinter(self.0) };
    }
}

impl Printer {
    /// Opens the printer whose null-terminated name is `name`, with the right to print.
    fn open(name: &[u16]) -> io::Result<Self> {
        let mut handle = PRINTER_HANDLE::default();
        // SAFETY: `name` ends in a null (every caller passes `wide`'s answer) and lives through the call, `handle` is a
        // valid place for one handle, and the defaults are optional.
        checked(unsafe { OpenPrinterW(name.as_ptr(), &mut handle, null()) })?;
        Ok(Self(handle))
    }

    /// The highest installed version of the printer's driver, or `None` when it is missing.
    fn driver(&self) -> io::Result<Option<Driver>> {
        let name = self.driver_name()?.to_lowercase();
        Ok(installed_drivers()?
            .into_iter()
            .filter(|(installed, _, _)| installed.to_lowercase() == name)
            .max_by_key(|(_, version, _)| *version)
            .map(|(_, _, driver)| driver))
    }

    /// The name of the driver.
    fn driver_name(&self) -> io::Result<String> {
        let buffer = protocol::read_sized(|buffer, needed| {
            // SAFETY: the handle is open, and the spooler writes at most the size of `buffer`.
            checked(unsafe { GetPrinterW(self.0, 2, buffer.as_mut_ptr().cast(), byte_len(buffer), needed) })
        })?;
        let info: &PRINTER_INFO_2W = first(&buffer)?;
        // SAFETY: the spooler filled the structure, and the pointer is null or leads to a null-terminated string in `buffer`.
        Ok(unsafe { text(info.pDriverName) })
    }
}

/// The names, versions and details of the drivers installed on this computer.
fn installed_drivers() -> io::Result<Vec<(String, u32, Driver)>> {
    let mut count = 0;
    let buffer = protocol::read_sized(|buffer, needed| {
        // SAFETY: a null server and environment are this computer's, the spooler writes at most the size of `buffer`,
        // and `count` is a valid place for one number.
        checked(unsafe { EnumPrinterDriversW(null(), null(), 8, buffer.as_mut_ptr().cast(), byte_len(buffer), needed, &mut count) })
    })?;
    let count = count as usize;
    if count > size_of_val(buffer.as_slice()) / size_of::<DRIVER_INFO_8W>() {
        return Err(io::Error::other("the spooler reported more drivers than it listed"));
    }
    // SAFETY: the spooler wrote `count` structures at the start of `buffer`, which has room for them and is aligned
    // for them, as `u64` is at least as strict as a pointer.
    let drivers = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<DRIVER_INFO_8W>(), count) };
    Ok(drivers
        .iter()
        .map(|info| {
            // SAFETY: the spooler filled the structure, and each pointer is null or leads to a null-terminated string in `buffer`.
            let (name, file, data_file) = unsafe { (text(info.pName), text(info.pDriverPath), text(info.pDataFile)) };
            (name, info.cVersion, Driver { file, data_file, xps: info.dwPrinterDriverAttributes & PRINTER_DRIVER_XPS != 0 })
        })
        .collect())
}

/// A started document on an open printer.
struct RawDocument<'a>(&'a Printer);

impl protocol::Document for RawDocument<'_> {
    fn start_page(&mut self) -> io::Result<()> {
        // SAFETY: the handle is open.
        checked(unsafe { StartPagePrinter(self.0.0) })
    }

    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
        let mut written = 0;
        // SAFETY: the handle is open, the spooler only reads the first `len` bytes of `data`, which has at least that
        // many, and `written` is a valid place for one number.
        checked(unsafe { WritePrinter(self.0.0, data.as_ptr().cast::<c_void>(), len, &mut written) })?;
        Ok(written as usize)
    }

    fn end_page(&mut self) -> io::Result<()> {
        // SAFETY: the handle is open.
        checked(unsafe { EndPagePrinter(self.0.0) })
    }

    fn end_document(&mut self) -> io::Result<()> {
        // SAFETY: the handle is open.
        checked(unsafe { EndDocPrinter(self.0.0) })
    }

    fn abort(&mut self) -> io::Result<()> {
        // SAFETY: the handle is open.
        checked(unsafe { AbortPrinter(self.0.0) })
    }
}

/// The thread's last error when `result` reports a failure.
fn checked(result: BOOL) -> io::Result<()> {
    if result == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// The size of `buffer` in bytes, as the spooler takes it.
fn byte_len(buffer: &[u64]) -> u32 {
    u32::try_from(size_of_val(buffer)).unwrap_or(u32::MAX)
}

/// A structure the spooler writes at the start of a buffer.
///
/// # Safety
/// Every bit pattern is a valid value, and the alignment is at most that of `u64`.
unsafe trait Info {}
// SAFETY: a C structure of numbers and raw pointers.
unsafe impl Info for PRINTER_INFO_2W {}

/// The structure at the start of `buffer`, or an error when the spooler's answer is too short for it.
fn first<T: Info>(buffer: &[u64]) -> io::Result<&T> {
    if size_of_val(buffer) < size_of::<T>() {
        return Err(io::Error::other("the spooler's answer is too short"));
    }
    // SAFETY: `buffer` is initialized, has room for a `T` and is aligned for one, and `Info` says any bytes make one.
    Ok(unsafe { &*buffer.as_ptr().cast::<T>() })
}

/// `text` in UTF-16 with a null at its end; an error when it has one inside, where Windows would cut it.
fn wide(text: &str) -> io::Result<Vec<u16>> {
    if text.contains('\0') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "the text has a null character in it"));
    }
    Ok(text.encode_utf16().chain([0]).collect())
}

/// The string at `start`, empty for a null pointer.
///
/// # Safety
/// `start` is null or leads to a string that ends in a null character and is alive during the call.
unsafe fn text(start: *const u16) -> String {
    if start.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises a null character at the end, and nothing after it is read.
    let units = unsafe {
        let len = (0..).take_while(|&at| *start.add(at) != 0).count();
        std::slice::from_raw_parts(start, len)
    };
    String::from_utf16_lossy(units)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A printer that doesn't exist is refused before a job starts, and a name with a null character in it is not cut
    /// to the name of another printer.
    #[test]
    fn a_printer_that_does_not_exist_gets_no_job() {
        for name in ["craft-win32 test: no such printer", "no such\0printer"] {
            assert!(driver(name).is_err(), "{name:?}");
            assert!(matches!(print_raw(name, "Job", b"%!PS", |_| true), Err(RawPrintError::Refused(_))), "{name:?}");
        }
    }

    /// The list is read from the real spooler, so a wrong structure level or size shows. It can be empty.
    #[test]
    fn every_installed_driver_has_a_name_and_a_file() {
        for (name, _, driver) in installed_drivers().expect("the spooler lists its drivers") {
            assert!(!name.is_empty());
            assert!(!driver.file.is_empty(), "{name}");
        }
    }

    #[test]
    fn xps_drivers_use_the_passthrough_data_type() {
        let mut driver = Driver { file: String::new(), data_file: String::new(), xps: false };
        assert_eq!(data_type(&driver), "RAW");
        driver.xps = true;
        assert_eq!(data_type(&driver), "XPS_PASS");
    }

    #[test]
    fn first_refuses_a_short_buffer() {
        assert!(first::<PRINTER_INFO_2W>(&[0]).is_err());
    }

    #[test]
    fn empty_data_is_refused_before_opening_the_printer() {
        let result = print_raw("craft-win32 test: no such printer", "Job", b"", |_| true);
        assert!(matches!(result, Err(RawPrintError::Refused(error)) if error.kind() == io::ErrorKind::InvalidInput));
    }
}
