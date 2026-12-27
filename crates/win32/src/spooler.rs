//! The print spooler: the driver of a printer, and a job of bytes passed to the printer as they are.

use std::ffi::c_void;
use std::io;
use std::ptr::null;

use windows_sys::Win32::Graphics::Printing::{
    AbortPrinter, ClosePrinter, DOC_INFO_1W, DRIVER_INFO_1W, DRIVER_INFO_8W, EndDocPrinter, EndPagePrinter, EnumPrinterDriversW, GetPrinterDriverW,
    GetPrinterW, OpenPrinterW, PRINTER_DRIVER_XPS, PRINTER_HANDLE, PRINTER_INFO_2W, StartDocPrinterW, StartPagePrinter, WritePrinter,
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
    /// The spooler has no job: the printer could not be opened or refused it.
    Refused(io::Error),
    /// The job started and was then aborted. Windows can't take back what a printer without a spool file already got.
    Aborted {
        /// The spooler's number for the job.
        job: u32,
        /// The failure.
        error: io::Error,
    },
}

/// The driver of the printer named `printer`. `None` when that driver is not installed on this computer, as for a
/// shared printer whose driver only its server has; this function doesn't install it. A network printer can hold the
/// call for as long as its server doesn't answer.
pub fn driver(printer: &str) -> io::Result<Option<Driver>> {
    Printer::open(&wide(printer)?)?.driver()
}

/// Sends `data` to the printer named `printer` as one job called `title`, and returns the job's number. The driver
/// doesn't draw or convert the data, so it must be in a language the printer reads. An XPSDrv or v4 driver gets it with
/// the data type `XPS_PASS`, and every other driver with `RAW`:
/// <https://learn.microsoft.com/en-us/previous-versions/troubleshoot/windows/win32/v4-print-driver-raw-mode-pcl-postscript>.
/// A null character in `title` becomes a space. The call returns once the spooler has all of the data, and a slow
/// printer or server can hold it.
pub fn print_raw(printer: &str, title: &str, data: &[u8]) -> Result<u32, RawPrintError> {
    let (printer, job) = start(printer, title).map_err(RawPrintError::Refused)?;
    match protocol::send(&mut RawDocument(&printer), data) {
        Ok(()) => Ok(job),
        Err(error) => Err(RawPrintError::Aborted { job, error }),
    }
}

/// Opens `printer` and starts a document on it.
fn start(printer: &str, title: &str) -> io::Result<(Printer, u32)> {
    let printer = Printer::open(&wide(printer)?)?;
    let driver = printer.driver()?.ok_or_else(|| io::Error::other("the printer's driver is not installed on this computer"))?;
    let mut title = wide(&title.replace('\0', " "))?;
    let mut data_type = wide(if driver.xps { "XPS_PASS" } else { "RAW" })?;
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

    /// The driver, or `None` when it isn't installed on this computer. `GetPrinterDriver` installs a missing driver, so
    /// the installed ones are looked up first.
    fn driver(&self) -> io::Result<Option<Driver>> {
        if !is_installed(&self.driver_name()?)? {
            return Ok(None);
        }
        let buffer = protocol::read_sized(|buffer, needed| {
            // SAFETY: the handle is open, a null environment is this computer's, and the spooler writes at most the
            // given number of bytes, which is the size of `buffer`.
            checked(unsafe { GetPrinterDriverW(self.0, null(), 8, buffer.as_mut_ptr().cast(), byte_len(buffer), needed) })
        })?;
        let info: &DRIVER_INFO_8W = first(&buffer)?;
        // SAFETY: the spooler filled the structure, so each string pointer is null or leads to a null-terminated string
        // in `buffer`, which is alive.
        let (file, data_file) = unsafe { (text(info.pDriverPath), text(info.pDataFile)) };
        Ok(Some(Driver { file, data_file, xps: info.dwPrinterDriverAttributes & PRINTER_DRIVER_XPS != 0 }))
    }

    /// The name of the driver.
    fn driver_name(&self) -> io::Result<String> {
        let buffer = protocol::read_sized(|buffer, needed| {
            // SAFETY: the handle is open, and the spooler writes at most the size of `buffer`.
            checked(unsafe { GetPrinterW(self.0, 2, buffer.as_mut_ptr().cast(), byte_len(buffer), needed) })
        })?;
        let info: &PRINTER_INFO_2W = first(&buffer)?;
        // SAFETY: as in `driver`.
        Ok(unsafe { text(info.pDriverName) })
    }
}

/// Whether the driver named `name` is installed on this computer.
fn is_installed(name: &str) -> io::Result<bool> {
    let mut count = 0;
    let buffer = protocol::read_sized(|buffer, needed| {
        // SAFETY: a null server and environment are this computer's, the spooler writes at most the size of `buffer`,
        // and `count` is a valid place for one number.
        checked(unsafe { EnumPrinterDriversW(null(), null(), 1, buffer.as_mut_ptr().cast(), byte_len(buffer), needed, &mut count) })
    })?;
    let count = count as usize;
    if count > size_of_val(buffer.as_slice()) / size_of::<DRIVER_INFO_1W>() {
        return Err(io::Error::other("the spooler reported more drivers than it listed"));
    }
    // SAFETY: the spooler wrote `count` structures at the start of `buffer`, which has room for them and is aligned
    // for them, as `u64` is at least as strict as a pointer.
    let drivers = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<DRIVER_INFO_1W>(), count) };
    // SAFETY: as in `driver`. Windows compares driver names without regard to case.
    Ok(drivers.iter().any(|driver| unsafe { text(driver.pName) }.eq_ignore_ascii_case(name)))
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

    fn abort(&mut self) {
        // SAFETY: the handle is open.
        unsafe { AbortPrinter(self.0.0) };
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
unsafe impl Info for DRIVER_INFO_8W {}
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
            assert!(matches!(print_raw(name, "Job", b"%!PS"), Err(RawPrintError::Refused(_))), "{name:?}");
        }
    }

    /// The list of installed drivers is read from the real spooler, so a wrong structure level or size shows.
    #[test]
    fn a_driver_that_does_not_exist_is_not_installed() {
        assert!(!is_installed("craft-win32 test: no such driver").expect("the spooler lists its drivers"));
    }
}
