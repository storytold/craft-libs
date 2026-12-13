use super::process::{chunk, command, launch_error, nonblocking};
use crate::{Deskew, ErrorKind, ScanError, ScanEvent, Source, guard};
use rustix::process::{Pid, Signal, kill_process_group};
use std::fs;
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

const PAGE_LIMIT: usize = 512;
const PAGE_BYTES: u64 = 128 * 1024 * 1024;
const JOB_BYTES: u64 = 512 * 1024 * 1024;
/// How long scanimage has, after it is asked to stop, to cancel the job on the scanner and eject the sheet in the
/// feeder before it is killed. A killed scanimage can leave the scanner's job open, so this is generous.
const STOP_GRACE: Duration = Duration::from_secs(10);

pub struct SaneJob {
    pub(super) args: Vec<String>,
    /// For [`Source::Auto`]: the glass's arguments, run when the feeder has no documents.
    pub(super) glass: Option<Vec<String>>,
    pub(super) feeder: bool,
    /// The source asked for; an automatic one keeps the glass's arguments in `glass`.
    pub(super) source: Source,
    /// Whether the driver was asked to straighten the feeder's pages.
    pub(super) deskew: Deskew,
    pub(super) dpi: u32,
    pub(super) device: String,
}

#[non_exhaustive]
pub struct SaneScan {
    pub files: Vec<(String, Vec<u8>)>,
    pub dpi: f64,
    pub warning: Option<String>,
    /// Whether the driver took its own deskew option for a feeder scan.
    pub deskew: Deskew,
    /// The source the pages came from: for an automatic source, the feeder (one side or both) or the glass it
    /// turned to.
    pub source: Source,
}

impl SaneScan {
    fn warn(&mut self, message: String) {
        self.warning = Some(match self.warning.take() {
            Some(reason) => format!("{reason}. {message}"),
            None => message,
        });
    }
}

#[derive(Default)]
struct Log {
    page: usize,
    percent: Option<u8>,
    completed: usize,
    diagnostic: Option<String>,
    empty: bool,
}

impl Log {
    fn line(&mut self, line: &str, report: &impl Fn(ScanEvent)) {
        let line = line.trim();
        if let Some(page) = line.strip_prefix("Scanning page ").and_then(|s| s.parse::<usize>().ok()) {
            self.page = page;
            self.percent = None;
            report(ScanEvent::SanePage { page, percent: None });
        } else if let Some(value) = line.strip_prefix("Progress:").and_then(|s| s.trim().strip_suffix('%')).and_then(|s| s.parse::<f64>().ok()) {
            if self.page > 0 && (0.0..=100.0).contains(&value) {
                let percent = Some(value.floor() as u8);
                if self.percent != percent {
                    self.percent = percent;
                    report(ScanEvent::SanePage { page: self.page, percent });
                }
            }
        } else if let Some((n, status)) = line.strip_prefix("Scanned page ").and_then(|s| s.split_once(". (scanner status = ")) {
            // scanimage can print this before the page's file is in place: `published` reports the count.
            if let Ok(page) = n.parse::<usize>()
                && page == self.completed + 1
                && matches!(status, "0)" | "5)")
            {
                self.completed = page;
            }
        } else if line.starts_with("scanimage:") {
            if line.to_ascii_lowercase().contains("out of documents") {
                self.empty = true;
            } else if !line.contains("rounded value of") {
                self.diagnostic = Some(line.to_string());
            }
        }
    }
}

// Progress overwrites the terminal line with CR; status records end in LF.
fn progress_bytes(state: &mut Log, line: &mut Vec<u8>, bytes: &[u8], report: &impl Fn(ScanEvent)) {
    for &b in bytes {
        if matches!(b, b'\r' | b'\n') {
            state.line(&String::from_utf8_lossy(line), report);
            line.clear();
        } else if line.len() < 2048 {
            line.push(b);
        }
    }
}

fn too_large(folder: &Path) -> bool {
    let mut size = 0u64;
    fs::read_dir(folder).into_iter().flatten().filter_map(Result::ok).filter_map(|f| f.metadata().ok()).any(|m| {
        size = size.saturating_add(m.len());
        m.len() > PAGE_BYTES || size > JOB_BYTES
    })
}

fn page_name(page: usize) -> String {
    format!("page-{page:06}.png")
}

/// Whether a page's file is in place and whole. scanimage writes `<name>.part` and renames it when the
/// page is done; the PNG signature and end chunk also cover versions that write the final name directly.
fn published(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else { return false };
    let mut head = [0; 8];
    let mut tail = [0; 12];
    file.read_exact(&mut head).is_ok()
        && head == *b"\x89PNG\r\n\x1a\n"
        && file.seek(SeekFrom::End(-12)).is_ok()
        && file.read_exact(&mut tail).is_ok()
        && tail == *b"\0\0\0\0IEND\xaeB\x60\x82"
}

/// Reports `ImagesScanned` for each further page whose file is in place, in order.
fn count_published(folder: &Path, count: &mut usize, limit: usize, report: &impl Fn(ScanEvent)) {
    while *count < limit && published(&folder.join(page_name(*count + 1))) {
        *count += 1;
        report(ScanEvent::ImagesScanned(*count as u32));
    }
}

fn read_page(path: &Path, limit: u64) -> Result<Option<Vec<u8>>, ScanError> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string().into()),
    };
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > limit {
        return Err(ScanError::new(ErrorKind::Limit, "The scan reached the data limit."));
    }
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") || !data.ends_with(b"\0\0\0\0IEND\xaeB\x60\x82") {
        return Err("The Linux scanner driver returned an incomplete page.".into());
    }
    Ok(Some(data))
}

/// What a scanimage exit status says stopped the scan. scanimage exits with the SANE status that ended it; the
/// codes are those of the SANE standard's status type (section 4.2.7).
fn stopped_by(status: i32) -> Option<ErrorKind> {
    Some(match status {
        2 => ErrorKind::Cancelled,
        3 => ErrorKind::Busy,
        6 => ErrorKind::PaperJam,
        7 => ErrorKind::FeederEmpty,
        8 => ErrorKind::CoverOpen,
        _ => return None,
    })
}

impl SaneJob {
    pub fn acquire(self, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent) + Sync) -> Result<SaneScan, ScanError> {
        self.acquire_with(command, cancelled, report)
    }

    fn acquire_with(
        self,
        mut command: impl FnMut() -> std::process::Command,
        cancelled: impl Fn() -> bool,
        report: impl Fn(ScanEvent) + Sync,
    ) -> Result<SaneScan, ScanError> {
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let lease = guard::lease(&self.device)?;
        let SaneJob { args, glass, feeder, source, deskew, dpi, device } = self;
        // scanimage says the feeder has no documents only once asked to scan it.
        let result = crate::capabilities::feeder_then_glass(source, |chosen| {
            let (args, feeder, deskew) = match (&glass, chosen) {
                (Some(glass), Source::Glass) => (glass.clone(), false, Deskew::NotAsked),
                _ => (args.clone(), feeder, deskew),
            };
            SaneJob { args, glass: None, feeder, source: chosen, deskew, dpi, device: device.clone() }.run(command(), &cancelled, &report)
        });
        lease.finished(result.as_ref().is_ok_and(|scan| scan.warning.is_none()));
        result
    }

    fn run(self, mut cmd: std::process::Command, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent) + Sync) -> Result<SaneScan, ScanError> {
        let folder = tempfile::Builder::new().prefix("craft-scan-").tempdir().map_err(|e| e.to_string())?;
        let limit = if self.feeder { PAGE_LIMIT } else { 1 };
        let mut child = cmd
            .process_group(0)
            .current_dir(folder.path())
            .args(&self.args)
            .args(["--format=png", "--progress", "--batch=page-%06d.png"])
            .arg(format!("--batch-count={limit}"))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(launch_error)?;
        report(ScanEvent::Scanning);
        let group = Pid::from_child(&child);
        let mut pipe = child.stderr.take().ok_or("Could not read scan progress.")?;
        let mut warning = None;
        // Why the scan stopped, for the error when no page arrived.
        let mut kind = None;
        let mut log = Log::default();
        let mut line = Vec::new();
        let mut buf = [0; 4096];
        let mut counted = 0;
        let supervision = (|| -> std::io::Result<_> {
            nonblocking(&pipe)?;
            let mut stopping = None;
            let mut next_check = Instant::now();
            let mut exited = None;
            loop {
                let n = chunk(&mut pipe, &mut buf)?;
                if let Some(n) = n {
                    progress_bytes(&mut log, &mut line, &buf[..n], &report);
                }
                count_published(folder.path(), &mut counted, limit, &report);
                let now = Instant::now();
                if exited.is_none()
                    && let Some(status) = child.try_wait()?
                {
                    exited = Some((status, now));
                    continue; // Drain again after observing exit, including a final short write.
                }
                if let Some((status, at)) = exited {
                    if cancelled() {
                        return Err(io::Error::new(io::ErrorKind::Interrupted, "Scan cancelled."));
                    }
                    if n == Some(0) {
                        return Ok(status);
                    }
                    if now.duration_since(at) > Duration::from_secs(2) {
                        return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "The scanner progress pipe did not finish."));
                    }
                } else if let Some(sent) = stopping {
                    if now.duration_since(sent) >= STOP_GRACE {
                        let _ = kill_process_group(group, Signal::KILL);
                    }
                } else {
                    if cancelled() {
                        warning = Some("Scan cancelled.".into());
                        kind = Some(ErrorKind::Cancelled);
                    } else if now >= next_check {
                        next_check = now + Duration::from_millis(200);
                        if too_large(folder.path()) {
                            warning = Some("The scan reached the data limit.".into());
                            kind = Some(ErrorKind::Limit);
                        }
                    }
                    if warning.is_some() {
                        let _ = kill_process_group(group, Signal::INT);
                        stopping = Some(now);
                    }
                }
                if n.unwrap_or(0) == 0 {
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        })();
        log.line(&String::from_utf8_lossy(&line), &report);
        count_published(folder.path(), &mut counted, limit, &report);
        let recover_spool = supervision.is_err();
        let (success, empty) = match supervision {
            Ok(status) => {
                let empty = log.empty || status.code() == Some(7);
                if kind.is_none() {
                    kind = if empty { Some(ErrorKind::FeederEmpty) } else { status.code().and_then(stopped_by) };
                }
                if warning.is_none() && !empty {
                    warning = log.diagnostic.or_else(|| (!status.success()).then(|| format!("The Linux scanner driver stopped ({status}).")));
                }
                (status.success(), empty)
            }
            Err(error) => {
                let _ = kill_process_group(group, Signal::KILL);
                let _ = child.wait();
                if kind.is_none() && error.kind() == io::ErrorKind::Interrupted {
                    kind = Some(ErrorKind::Cancelled);
                }
                warning = Some(error.to_string());
                (false, log.empty)
            }
        };
        let mut result = SaneScan { files: Vec::new(), dpi: f64::from(self.dpi), warning, deskew: self.deskew, source: self.source };
        let mut remaining = JOB_BYTES;
        let last = if !recover_spool && (result.warning.is_some() || !success) { log.completed.min(limit) } else { limit };
        for page in 1..=last {
            let name = page_name(page);
            match read_page(&folder.path().join(&name), remaining.min(PAGE_BYTES)) {
                Ok(Some(data)) => {
                    remaining -= data.len() as u64;
                    result.files.push((name, data));
                }
                Ok(None) if page > log.completed => break,
                Err(e) => {
                    kind.get_or_insert(e.kind());
                    result.warn(e.to_string());
                    break;
                }
                Ok(None) => {
                    result.warn("A completed scan page was missing.".into());
                    break;
                }
            }
        }
        if result.files.is_empty() {
            let message = result
                .warning
                .unwrap_or_else(|| if empty { "The document feeder is empty.".into() } else { "The Linux scanner driver returned no pages.".into() });
            return Err(ScanError::new(kind.unwrap_or(if empty { ErrorKind::FeederEmpty } else { ErrorKind::Other }), message));
        }
        if result.files.len() == PAGE_LIMIT {
            result.warn("The scan reached the page limit.".into());
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A job's command for a test that expects scanimage to run once.
    fn once(cmd: std::process::Command) -> impl FnMut() -> std::process::Command {
        let mut cmd = Some(cmd);
        move || cmd.take().expect("the job runs scanimage once")
    }
    #[test]
    fn inherited_stderr_drains_after_the_driver_exits() {
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            device: format!("sane-test-{}", line!()),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "(sleep 0.25; echo 'scanimage: feeder fault' >&2) & exit 0"]);
        assert!(job.acquire_with(once(cmd), || false, |_| {}).err().unwrap().message().contains("feeder fault"));
    }

    #[test]
    fn a_device_whose_job_failed_is_not_sent_another_at_once() {
        let device = format!("sane-test-{}", line!());
        let failing =
            SaneJob { args: vec![], glass: None, feeder: false, source: Source::Glass, deskew: Deskew::NotAsked, dpi: 300, device: device.clone() };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo 'scanimage: sane_start: Device busy' >&2; exit 1"]);
        let first = failing.acquire_with(once(cmd), || false, |_| {});
        assert!(first.as_ref().map_or(true, |scan| scan.warning.is_some()), "the first job must not end cleanly");
        let marker = tempfile::tempdir().unwrap();
        let started = marker.path().join("started");
        let second = SaneJob { args: vec![], glass: None, feeder: false, source: Source::Glass, deskew: Deskew::NotAsked, dpi: 300, device };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.arg("-c").arg(format!("touch '{}'", started.display()));
        let refused = second.acquire_with(once(cmd), || false, |_| {}).err().expect("the second job is refused");
        assert_eq!(refused.kind(), ErrorKind::Resting, "{refused}");
        assert!(!started.exists(), "the second job reached the driver");
    }

    #[test]
    fn a_driver_that_stops_before_any_page_says_why() {
        for (status, kind) in
            [(3, ErrorKind::Busy), (6, ErrorKind::PaperJam), (7, ErrorKind::FeederEmpty), (8, ErrorKind::CoverOpen), (9, ErrorKind::Other)]
        {
            let job = SaneJob {
                args: vec![],
                glass: None,
                feeder: true,
                source: Source::Feeder,
                deskew: Deskew::Unavailable,
                dpi: 300,
                device: format!("sane-test-{}-{status}", line!()),
            };
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c").arg(format!("echo 'scanimage: sane_start: the driver stopped' >&2; exit {status}"));
            let error = job.acquire_with(once(cmd), || false, |_| {}).err().expect("no page arrived");
            assert_eq!(error.kind(), kind, "exit {status}: {error}");
        }
    }

    #[test]
    fn an_automatic_scan_takes_the_glass_only_when_the_feeder_has_no_documents() {
        // The feeder's exit status (0: it delivers), the pages and runs that follow, the source asked for and the
        // source the scan reports.
        for (feeder_status, pages, runs, asked, scanned) in [
            (7, 1, "--source=ADF\n--source=Flatbed\n", Source::Auto, Source::Glass),
            (6, 0, "--source=ADF\n", Source::Auto, Source::Glass),
            (0, 1, "--source=ADF\n", Source::AutoDuplex, Source::Duplex),
        ] {
            let marker = tempfile::tempdir().unwrap();
            let log = marker.path().join("runs");
            let script = format!(
                r#"echo "$1" >> '{}'
                if [ "$1" = --source=ADF ] && [ {feeder_status} != 0 ]; then echo 'scanimage: sane_start: the feeder stopped' >&2; exit {feeder_status}; fi
                printf '\211PNG\r\n\032\n\000\000\000\000IEND\256B\140\202' > page-000001.png
                echo 'Scanned page 1. (scanner status = 0)' >&2"#,
                log.display()
            );
            let job = SaneJob {
                args: vec!["--source=ADF".into()],
                glass: Some(vec!["--source=Flatbed".into()]),
                feeder: true,
                source: asked,
                deskew: Deskew::Unavailable,
                dpi: 300,
                device: format!("sane-test-{}-{feeder_status}", line!()),
            };
            let command = || {
                let mut cmd = std::process::Command::new("/bin/sh");
                cmd.arg("-c").arg(&script).arg("scanimage");
                cmd
            };
            let result = job.acquire_with(command, || false, |_| {});
            assert_eq!(result.as_ref().map_or(0, |scan| scan.files.len()), pages, "feeder exit {feeder_status}");
            match result {
                Ok(scan) => assert_eq!(scan.source, scanned, "feeder exit {feeder_status}"),
                Err(e) => assert!(pages == 0 && e.kind() == ErrorKind::PaperJam, "a jam is the scan's error: {e}"),
            }
            assert_eq!(std::fs::read_to_string(&log).unwrap(), runs);
        }
    }

    #[test]
    fn cancelling_after_driver_exit_keeps_the_completed_page() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = AtomicBool::new(false);
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            printf '\211PNG\r\n\032\n\000\000\000\000IEND\256B\140\202' > page-000001.png
            echo 'Scanned page 1. (scanner status = 0)' >&2
            (while kill -0 "$$" 2>/dev/null; do sleep 0.01; done
             echo 'Scanning page 2' >&2; exec sleep 8) &
        "#,
        ]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            device: format!("sane-test-{}", line!()),
        };
        let scan = job
            .acquire_with(
                once(cmd),
                || stop.load(Ordering::Acquire),
                |event| {
                    if matches!(event, ScanEvent::SanePage { page: 2, .. }) {
                        stop.store(true, Ordering::Release);
                    }
                },
            )
            .unwrap();
        assert_eq!(scan.files.len(), 1);
        assert_eq!(scan.files[0].0, "page-000001.png");
        assert_eq!(scan.warning.as_deref(), Some("Scan cancelled."));
    }

    #[test]
    fn a_page_counts_as_scanned_only_once_its_file_is_in_place() {
        // As scanimage can: "Scanned page 1" is printed before the page's file is renamed into place.
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            echo 'Scanning page 1' >&2
            printf '\211PNG\r\n\032\n' > page-000001.png.part
            echo 'Scanned page 1. (scanner status = 5)' >&2
            sleep 0.3
            echo 'Scanning page 2' >&2
            printf '\000\000\000\000IEND\256B\140\202' >> page-000001.png.part
            mv page-000001.png.part page-000001.png
            echo 'scanimage: sane_start: Document feeder out of documents' >&2
            exit 7
        "#,
        ]);
        let events = std::sync::Mutex::new(Vec::new());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            device: format!("sane-test-{}", line!()),
        };
        let scan = job.acquire_with(once(cmd), || false, |event| events.lock().unwrap().push(event)).unwrap();
        assert_eq!(scan.files.len(), 1);
        let events = events.into_inner().unwrap();
        let counted = events.iter().position(|e| *e == ScanEvent::ImagesScanned(1)).expect("the page is counted");
        let next = events.iter().position(|e| matches!(e, ScanEvent::SanePage { page: 2, .. })).expect("page 2 starts");
        assert!(counted > next, "counted before its file was in place: {events:?}");
        assert_eq!(events.iter().filter(|e| matches!(e, ScanEvent::ImagesScanned(_))).count(), 1);
    }

    #[test]
    fn progress_is_per_page_and_an_interrupted_page_is_not_complete() {
        let input=b"Scanning page 1\nProgress: 22.7%\rProgress: 100.0%\rScanned page 1. (scanner status = 5)\nScanning page 2\nProgress: 12.4%\rscanimage: sane_read: Operation was canceled\n";
        let events = std::cell::RefCell::new(Vec::new());
        let mut log = Log::default();
        progress_bytes(&mut log, &mut Vec::new(), input, &|event| events.borrow_mut().push(event));
        assert_eq!(log.completed, 1);
        assert!(events.borrow().contains(&ScanEvent::SanePage { page: 2, percent: Some(12) }));
        assert!(log.diagnostic.unwrap().contains("canceled"));
    }
}
