//! Windows: the PostScript route. A job drawn into the XPS print API reaches the driver as RGB,
//! so a PostScript driver turns the document's CMYK into RGB and back, and it prints paler than
//! from a program that sends PostScript. When Ghostscript is installed and the driver takes
//! `POSTSCRIPT_PASSTHROUGH`, each sheet is converted to EPS by Ghostscript (`eps2write`: device
//! CMYK and grey as in the document, overprint kept; see the README for spot colours) and passed
//! through the driver, which still applies the job's validated settings. This is the one place
//! a program is started, and only an installed Ghostscript, before anything is sent: it is
//! stopped when the job is cancelled or after [`GHOSTSCRIPT_TIMEOUT`], and whenever the route
//! does not apply the job takes the XPS route as before. The rules here compile under
//! `cfg(any(windows, test))`, so they are tested on every platform.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

/// How long Ghostscript may take to convert one job before it is stopped and the job takes the
/// XPS route.
#[cfg_attr(not(windows), expect(dead_code, reason = "used by windows.rs"))]
pub(crate) const GHOSTSCRIPT_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The newest `gswin64c.exe` among Ghostscript's install folders (`gs10.04.0`, …, each with
/// `bin\gswin64c.exe`), by version. Folders that aren't a version, and those whose program
/// `is_file` doesn't find, are skipped, so a leftover newer folder doesn't hide a working older
/// install.
pub(crate) fn newest_ghostscript(folders: impl IntoIterator<Item = PathBuf>, is_file: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    folders
        .into_iter()
        .filter_map(|folder| {
            let name = folder.file_name()?.to_str()?.strip_prefix("gs")?.to_string();
            let version: Vec<u32> = name.split('.').map(str::parse).collect::<Result<_, _>>().ok()?;
            let exe = folder.join("bin").join("gswin64c.exe");
            is_file(&exe).then_some((version, exe))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, exe)| exe)
}

/// Ghostscript's arguments: every page of `pdf` to its own EPS in `dir` (`sheet-1.eps`, …), its
/// colours unchanged — or grey for a greyscale job. `None` when `dir` holds a `%` and isn't
/// Unicode: Ghostscript reads the output name as a pattern, so a literal `%` must be doubled.
pub(crate) fn ghostscript_args(pdf: &Path, dir: &Path, grayscale: bool) -> Option<Vec<OsString>> {
    let folder = match dir.to_str() {
        Some(dir) => OsString::from(dir.replace('%', "%%")),
        None if dir.as_os_str().as_encoded_bytes().contains(&b'%') => return None,
        None => dir.as_os_str().to_owned(),
    };
    let mut args: Vec<OsString> = ["-q", "-dNOPAUSE", "-dBATCH", "-dSAFER", "-sDEVICE=eps2write"].map(OsString::from).into();
    if grayscale {
        args.extend(["-sColorConversionStrategy=Gray", "-dProcessColorModel=/DeviceGray"].map(OsString::from));
    }
    let mut output = OsString::from("-sOutputFile=");
    output.push(Path::new(&folder).join("sheet-%d.eps"));
    args.push(output);
    args.push(pdf.into());
    Some(args)
}

/// Where a sheet goes on the paper (points from its top-left): centred at 100%. A job that may
/// shrink is made smaller only when the paper is; an exact-size job is never resized, and paper
/// smaller than the sheet clips it, as on the XPS route.
pub(crate) fn sheet_box(paper: (f64, f64), sheet: (f64, f64), exact: bool) -> (f64, f64, f64, f64) {
    let scale = if exact { 1.0 } else { (paper.0 / sheet.0).min(paper.1 / sheet.1).min(1.0) };
    let (w, h) = (sheet.0 * scale, sheet.1 * scale);
    ((paper.0 - w) / 2.0, (paper.1 - h) / 2.0, w, h)
}

/// Whether EPS files of these sizes fit the transport's limits: each at most `per_sheet` bytes
/// and all together at most `per_job`. Checked before any is read.
pub(crate) fn within_limits(sizes: &[u64], per_sheet: usize, per_job: usize) -> bool {
    let (per_sheet, per_job) = (per_sheet as u64, per_job as u64);
    sizes.iter().all(|&size| size <= per_sheet)
        && sizes.iter().try_fold(0u64, |total, &size| total.checked_add(size)).is_some_and(|total| total <= per_job)
}

/// How waiting for Ghostscript ended.
#[derive(Debug)]
pub(crate) enum Waited {
    Exited(ExitStatus),
    /// Stopped after the deadline.
    TimedOut,
    /// Stopped because `cancelled` said so.
    Cancelled,
    /// Its state could not be read; it was stopped.
    Failed(#[cfg_attr(not(windows), expect(dead_code, reason = "logged by windows.rs"))] std::io::Error),
}

/// How long a killed Ghostscript is given to end before it is left behind.
const KILL_GRACE: Duration = Duration::from_secs(5);

/// Waits for `child` until it exits, `timeout` passes or `cancelled` returns `true`; in the last
/// two cases, and if its state can't be read, the child is killed and given [`KILL_GRACE`] to end.
/// A killed process can stay until its pending I/O completes (a temp folder on a network volume),
/// so the print thread never waits for it without a limit.
pub(crate) fn wait(child: &mut Child, timeout: Duration, cancelled: impl Fn() -> bool) -> Waited {
    let deadline = Instant::now() + timeout;
    let stopped = |child: &mut Child, how: Waited| {
        let _ = child.kill();
        let grace = Instant::now() + KILL_GRACE;
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < grace {
            std::thread::sleep(Duration::from_millis(10));
        }
        how
    };
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Waited::Exited(status),
            Ok(None) if cancelled() => return stopped(child, Waited::Cancelled),
            Ok(None) if Instant::now() >= deadline => return stopped(child, Waited::TimedOut),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return stopped(child, Waited::Failed(e)),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use craft_ui::testing::trial;

    #[trial]
    fn the_newest_installed_ghostscript_is_chosen_by_version() {
        let root = PathBuf::from("C:/Program Files/gs");
        let exe = |n: &str| root.join(n).join("bin").join("gswin64c.exe");
        let folders = || ["gs9.56.1", "gs10.01.2", "gs10.4.0", "gs10.5.0", "fonts", "gsview"].map(|n| root.join(n));
        // gs10.5.0 is a leftover folder without its program: the newest working install wins.
        let installed = [exe("gs9.56.1"), exe("gs10.01.2"), exe("gs10.4.0")];
        assert_eq!(newest_ghostscript(folders(), |p| installed.iter().any(|i| i == p)), Some(exe("gs10.4.0")));
        assert_eq!(newest_ghostscript(folders(), |_| false), None);
        assert_eq!(newest_ghostscript([root.join("fonts")], |_| true), None);
    }

    #[trial]
    fn a_greyscale_job_asks_ghostscript_for_grey() {
        let args = |grey| ghostscript_args(Path::new("job.pdf"), Path::new("dir"), grey).unwrap();
        assert!(!args(false).iter().any(|a| a.to_string_lossy().contains("ColorConversionStrategy")));
        assert!(args(true).iter().any(|a| a == "-sColorConversionStrategy=Gray"));
    }

    #[trial]
    fn a_percent_sign_in_the_temp_folder_is_not_read_as_a_page_number() {
        let args = ghostscript_args(Path::new("100%.pdf"), Path::new("Temp%work"), false).unwrap();
        let mut output = OsString::from("-sOutputFile=");
        output.push(Path::new("Temp%%work").join("sheet-%d.eps"));
        assert!(args.contains(&output), "{args:?}");
        // The input is a plain file name, not a pattern.
        assert_eq!(args.last().unwrap(), "100%.pdf");
    }

    #[trial]
    fn a_postscript_sheet_is_centred_and_only_a_shrinkable_one_is_resized() {
        let a4 = (595.0, 842.0);
        for exact in [false, true] {
            assert_eq!(sheet_box(a4, a4, exact), (0.0, 0.0, 595.0, 842.0));
            // The driver's A4 a fraction of a point larger: the sheet stays at 100%, centred.
            let (x, y, w, h) = sheet_box((595.3, 842.4), a4, exact);
            assert!((x - 0.15).abs() < 1e-9 && (y - 0.2).abs() < 1e-9 && (w, h) == a4, "{x} {y} {w} {h}");
        }
        // A5 paper for an A4 sheet: shrunk to fit and centred, or at 100% and clipped.
        let (x, y, w, h) = sheet_box((420.0, 595.0), a4, false);
        assert!((w - 420.0).abs() < 1e-9 && (h - 842.0 * 420.0 / 595.0).abs() < 1e-9 && x == 0.0 && y > 0.0);
        let (x, y, w, h) = sheet_box((420.0, 595.0), a4, true);
        assert!((w, h) == a4 && x < 0.0 && y < 0.0);
    }

    #[trial]
    fn eps_sizes_are_checked_per_sheet_and_per_job() {
        assert!(within_limits(&[10, 20], 20, 30));
        assert!(!within_limits(&[10, 21], 20, 100));
        assert!(!within_limits(&[20, 20], 20, 30));
        assert!(!within_limits(&[u64::MAX, u64::MAX], usize::MAX, usize::MAX));
    }

    #[cfg(unix)]
    #[trial]
    fn a_slow_or_cancelled_conversion_is_stopped() {
        use std::os::unix::process::ExitStatusExt;
        let sleeping = || std::process::Command::new("sleep").arg("30").spawn().unwrap();
        // Killed, not waited for: the reaped child ended on a signal, not by finishing its sleep.
        let killed = |child: &mut Child| child.try_wait().unwrap().is_some_and(|s| s.signal().is_some());
        let mut child = sleeping();
        assert!(matches!(wait(&mut child, Duration::from_millis(200), || false), Waited::TimedOut));
        assert!(killed(&mut child));
        let mut child = sleeping();
        assert!(matches!(wait(&mut child, Duration::from_secs(60), || true), Waited::Cancelled));
        assert!(killed(&mut child));
        let mut done = std::process::Command::new("true").spawn().unwrap();
        assert!(matches!(wait(&mut done, Duration::from_secs(60), || false), Waited::Exited(s) if s.success()));
    }
}
