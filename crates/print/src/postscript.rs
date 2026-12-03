//! Windows: the PostScript route. A job drawn into the XPS print API reaches the driver as RGB,
//! so the document's CMYK is turned into RGB and back by the driver and prints paler than from a
//! program that sends PostScript. When Ghostscript is installed and the driver
//! takes `POSTSCRIPT_PASSTHROUGH`, each sheet is converted to EPS by Ghostscript (colours as in
//! the document: CMYK, spot colours, overprint) and passed through the driver, which still
//! applies the job's validated settings. Without either, the job takes the XPS route as before.
//! This is the one place a program is started, and only an installed Ghostscript: where it is
//! blocked or fails before submission, the job takes the XPS route.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The newest `gswin64c.exe` among Ghostscript's install folders (`gs10.04.0`, …, each with
/// `bin\gswin64c.exe`), by version; folders that aren't a version are skipped.
pub(crate) fn newest_ghostscript(folders: impl IntoIterator<Item = PathBuf>) -> Option<PathBuf> {
    folders
        .into_iter()
        .filter_map(|folder| {
            let name = folder.file_name()?.to_str()?.strip_prefix("gs")?.to_string();
            let version: Vec<u32> = name.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
            Some((version, folder.join("bin").join("gswin64c.exe")))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, exe)| exe)
}

/// Ghostscript's arguments: every page of `pdf` to its own EPS (`pattern` holds `%d`), its
/// colours unchanged — or grey for a greyscale job.
pub(crate) fn ghostscript_args(pdf: &Path, pattern: &Path, grayscale: bool) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=eps2write"].map(OsString::from).into();
    if grayscale {
        args.extend(["-sColorConversionStrategy=Gray", "-dProcessColorModel=/DeviceGray"].map(OsString::from));
    }
    let mut output = OsString::from("-sOutputFile=");
    output.push(pattern);
    args.push(output);
    args.push(pdf.into());
    args
}

/// Where a sheet goes on the paper (points from its top-left): centred, at 100%, smaller only
/// when the paper is.
pub(crate) fn sheet_box(paper: (f64, f64), sheet: (f64, f64)) -> (f64, f64, f64, f64) {
    let scale = (paper.0 / sheet.0).min(paper.1 / sheet.1).min(1.0);
    let (w, h) = (sheet.0 * scale, sheet.1 * scale);
    ((paper.0 - w) / 2.0, (paper.1 - h) / 2.0, w, h)
}

#[cfg(windows)]
pub(crate) mod windows {
    use std::os::windows::process::CommandExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use crate::rgb::{DevMode, PostScriptJob, PostScriptSheet};
    use crate::{Cancel, Error};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CONVERSION_LIMIT: Duration = Duration::from_secs(120);
    const MAX_EPS_BYTES: u64 = 512 * 1024 * 1024;

    pub(crate) struct Prepared {
        settings: DevMode,
        page_size: (f64, f64),
        rect: (f64, f64, f64, f64),
        pages: Vec<Vec<u8>>,
    }

    /// The configured absolute executable, or the newest installed console program.
    pub(crate) fn ghostscript() -> Option<PathBuf> {
        if let Some(program) = std::env::var_os("CRAFT_PRINT_GHOSTSCRIPT") {
            let program = PathBuf::from(program);
            return (program.is_absolute() && program.is_file()).then_some(program);
        }
        let root = std::env::var_os("ProgramFiles")?;
        let folders = std::fs::read_dir(Path::new(&root).join("gs"))
            .ok()?
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|folder| folder.join("bin").join("gswin64c.exe").is_file());
        super::newest_ghostscript(folders)
    }

    /// Prepare all sheets before any native print job exists. Unavailable settings, converter
    /// failure and oversized converter output may use XPS. Explicit cancellation is terminal.
    pub(crate) fn prepare(
        program: &Path,
        printer: &str,
        settings: DevMode,
        pdf: &Path,
        sheets: ((f64, f64), usize),
        grayscale: bool,
        cancel: &Cancel,
    ) -> Result<Option<Prepared>, Error> {
        let (page_size, count) = sheets;
        cancel.check_cancelled()?;
        let Ok(page) = crate::rgb::page(printer, Some(&settings)) else { return Ok(None) };
        let Some(dir) = pdf.parent() else { return Ok(None) };
        let Ok(mut child) = Command::new(program)
            .args(super::ghostscript_args(pdf, &dir.join("sheet-%d.eps"), grayscale))
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return Ok(None);
        };
        let deadline = Instant::now() + CONVERSION_LIMIT;
        loop {
            let cancelled = cancel.check_cancelled();
            if cancelled.is_ok() && Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(_)) => return Ok(None),
                    Ok(None) => {
                        std::thread::sleep(Duration::from_millis(25));
                        continue;
                    }
                    Err(_) => {}
                }
            }
            let _ = child.kill();
            let _ = child.wait();
            cancelled?;
            return Ok(None);
        }
        let mut pages = Vec::new();
        let mut remaining = MAX_EPS_BYTES;
        for index in 1..=count {
            cancel.check_cancelled()?;
            let path = dir.join(format!("sheet-{index}.eps"));
            let Ok(size) = path.metadata().map(|metadata| metadata.len()) else { return Ok(None) };
            if size == 0 || size > remaining {
                return Ok(None);
            }
            let Ok(bytes) = std::fs::read(path) else { return Ok(None) };
            remaining -= size;
            pages.push(bytes);
        }
        let rect = super::sheet_box(page.paper, page_size);
        Ok(Some(Prepared { settings, page_size, rect, pages }))
    }

    impl Prepared {
        /// Once the GDI transport is called, surface its result without submitting to XPS.
        pub(crate) fn send(self, printer: &str, title: &str, progress: &mut dyn FnMut(usize)) -> crate::rgb::Result<()> {
            let sheets: Vec<_> = self.pages.iter().map(|eps| PostScriptSheet { eps, size: self.page_size, rect: self.rect }).collect();
            let target = PostScriptJob { printer, settings: Some(&self.settings), title, output_file: None };
            crate::rgb::print_postscript(&target, &sheets, progress)
        }
    }
}
