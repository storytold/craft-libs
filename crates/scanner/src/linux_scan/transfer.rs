use super::options;
use super::process::{Driver, busy, chunk, command, nonblocking};
use crate::{Deskew, ErrorKind, ScanError, ScanEvent, Source, guard};
use rustix::process::Signal;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

const PAGE_LIMIT: usize = 512;
const PAGE_BYTES: u64 = 128 * 1024 * 1024;
const JOB_BYTES: u64 = 512 * 1024 * 1024;
/// How long scanimage has, after it is asked to stop, to cancel the job on the scanner and eject the sheet in the
/// feeder before it is killed. A killed scanimage can leave the scanner's job open, so this is generous.
const STOP_GRACE: Duration = Duration::from_secs(10);

#[cfg(test)]
thread_local! {
    /// The grace period on a test's own thread, so a test of the kill does not wait out the real one.
    static TEST_STOP_GRACE: std::cell::Cell<Duration> = const { std::cell::Cell::new(STOP_GRACE) };
}

/// [`STOP_GRACE`], or the one a test set for its thread.
fn stop_grace() -> Duration {
    #[cfg(test)]
    return TEST_STOP_GRACE.with(std::cell::Cell::get);
    #[cfg(not(test))]
    STOP_GRACE
}

/// What a job's driver sets itself rather than through this crate's settings, so it may change between preparing the
/// job and scanning: the resolution options it keeps (`dpi`), its straightening switch (`deskew`), and whether it sets
/// the source, the colour or a scan size itself.
#[derive(Clone, Debug, Default)]
pub(super) struct Hardware {
    pub(super) dpi: Vec<&'static str>,
    pub(super) deskew: Option<String>,
    pub(super) source: bool,
    pub(super) colour: bool,
    pub(super) size: bool,
}

pub struct SaneJob {
    pub(super) args: Vec<String>,
    /// For [`Source::Auto`]: the glass job's arguments, what its driver said of deskew, and what it sets itself, run
    /// and reported when the feeder has no documents.
    pub(super) glass: Option<(Vec<String>, Deskew, Hardware)>,
    pub(super) feeder: bool,
    /// The source asked for; an automatic one keeps the glass's arguments in `glass`.
    pub(super) source: Source,
    /// Whether the driver was asked to straighten the feeder's pages.
    pub(super) deskew: Deskew,
    pub(super) dpi: u32,
    /// What only the driver controls, checked against the returned pages: see [`confirmed`].
    pub(super) hardware: Hardware,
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
    /// Set when the driver was killed while it may still have held the scanner's job.
    check: Option<crate::DeviceCheck>,
}

impl SaneScan {
    /// The pages are usable, but the driver had to be killed before it ended the scanner's job itself, so the scanner
    /// may still hold that job. When this returns `Some`, check independently that the scanner is idle and confirm
    /// it before another scan: until then the device takes no job in this process.
    pub fn check_before_retry(&self) -> Option<&crate::DeviceCheck> {
        self.check.as_ref().filter(|check| check.required())
    }

    fn warn(&mut self, message: String) {
        self.warning = Some(match self.warning.take() {
            Some(reason) => crate::error::joined(&reason, &message),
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
    /// A page whose scan began but whose read ended with "no documents": a feeder failure, not an empty feeder.
    misfed: Option<usize>,
    /// The last diagnostic says the device could not be opened because it is busy.
    busy: bool,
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
            {
                match status {
                    "0)" | "5)" => self.completed = page,
                    "7)" => self.misfed = Some(page),
                    _ => {}
                }
            }
        } else if line.starts_with("scanimage:") {
            if line.to_ascii_lowercase().contains("out of documents") {
                self.empty = true;
            } else if !line.contains("rounded value of") {
                // Another program took the scanner after it was prepared: scanimage could not open it.
                self.busy = busy(line);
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

// A completed page can be renamed into place during forced cleanup.
fn after_cleanup<T>(cleanup: impl FnOnce() -> T, folder: &Path, counted: &mut usize, limit: usize, report: &impl Fn(ScanEvent)) -> T {
    let outcome = cleanup();
    count_published(folder, counted, limit, report);
    outcome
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
    if !png_whole(&data) {
        return Err("The Linux scanner driver returned an incomplete page.".into());
    }
    Ok(Some(data))
}

/// The checksum a PNG chunk ends with, over its type and data: CRC-32 as the PNG specification gives it.
fn png_crc(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut bit = 0;
            while bit < 8 {
                c = if c & 1 == 1 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
                bit += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |crc, &byte| TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8))
}

/// Whether `png` is a whole PNG file as far as its chunks say: the signature, then chunks that each end where the next
/// begins and carry their checksum, the header first, image data among them, and the end chunk last with nothing
/// after it. The image data is not decoded.
fn png_whole(png: &[u8]) -> bool {
    let Some(mut rest) = png.strip_prefix(b"\x89PNG\r\n\x1a\n") else { return false };
    let (mut first, mut image) = (true, false);
    loop {
        let Some(length) = rest.first_chunk::<4>().map(|length| u32::from_be_bytes(*length) as usize) else { return false };
        // Checked: where an address has 32 bits, a length near its limit would overflow these sums.
        let Some(chunk) = length.checked_add(12).and_then(|whole| rest.get(..whole)) else { return false };
        let (body, crc) = chunk[4..].split_at(length + 4);
        let kind = &body[..4];
        if *crc != png_crc(body).to_be_bytes() || first != (kind == b"IHDR") {
            return false;
        }
        (first, image) = (false, image || kind == b"IDAT");
        rest = &rest[chunk.len()..];
        if kind == b"IEND" {
            return image && rest.is_empty();
        }
    }
}

/// Why a scan stopped when a page that arrived could not be read. The page shows the feeder was not empty before
/// it, so its own failure, such as the data limit, replaces a feeder-empty status, and an automatic scan does not
/// turn to the glass. Any other earlier reason stays.
fn page_failure(stopped: Option<ErrorKind>, page: ErrorKind) -> ErrorKind {
    match stopped {
        None | Some(ErrorKind::FeederEmpty) => page,
        Some(kind) => kind,
    }
}

/// The reservation every job of one SANE device shares, whatever device ID its scanner was given: `sane:` and the
/// device name the job passes to the driver.
fn endpoint_key(args: &[String]) -> Option<String> {
    args.iter().find_map(|arg| arg.strip_prefix("--device-name=")).map(|id| format!("sane:{id}"))
}

/// Read pages `1..=last` from the spool into `result`, at most the job's byte limit in all; a page past `completed`
/// that is not there ends the scan. A completed page that is missing or cannot be read is the scan's failure, said
/// once, and the pages the driver completed after it are still read; past them, a page that cannot be read ends the
/// scan. A cancel between pages, or once they are read, still keeps the pages the driver completed, reads none past
/// them, and makes the scan a cancelled one rather than a clean one.
fn collect(folder: &Path, last: usize, completed: usize, cancelled: &dyn Fn() -> bool, result: &mut SaneScan, kind: &mut Option<ErrorKind>) {
    let mut remaining = JOB_BYTES;
    // A cancel seen here is kept: the caller's check may answer yes only once. For the same reason, a cancel the
    // supervision already recorded (`kind`) counts here without the check answering yes again.
    let recorded = *kind == Some(ErrorKind::Cancelled);
    let mut stopped = false;
    for page in 1..=last {
        if page > completed && (recorded || cancelled()) {
            stopped = true;
            break;
        }
        let name = page_name(page);
        let failure = match read_page(&folder.join(&name), remaining.min(PAGE_BYTES)) {
            Ok(Some(data)) => {
                remaining -= data.len() as u64;
                result.files.push((name, data));
                continue;
            }
            Ok(None) if page > completed => break,
            Err(e) => e,
            Ok(None) => "A completed scan page was missing.".into(),
        };
        *kind = Some(page_failure(*kind, failure.kind()));
        if !result.warning.as_deref().is_some_and(|said| said.contains(failure.message())) {
            result.warn(failure.message().to_owned());
        }
        if page > completed {
            break;
        }
    }
    if (stopped || cancelled()) && *kind != Some(ErrorKind::Cancelled) {
        // An empty feeder is no reason left once the scan is cancelled: it would send an automatic scan on to the
        // glass. A failure the scanner reported (a jam, an open cover) stays the reason.
        if matches!(*kind, None | Some(ErrorKind::FeederEmpty)) {
            *kind = Some(ErrorKind::Cancelled);
        }
        result.warn("Scan cancelled.".into());
    }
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

fn stop_warning(previous: Option<String>, error: &io::Error, cleanup: io::Result<()>) -> String {
    let reason = error.to_string();
    let message = match previous {
        Some(old) if old != reason => crate::error::joined(&old, &reason),
        _ => reason,
    };
    match cleanup {
        Ok(()) => message,
        Err(stop) => crate::error::joined(&message, &stop.to_string()),
    }
}

impl SaneJob {
    /// Use a unique folder under the process temporary directory. See [`Self::acquire_in`]
    /// for applications that manage spool storage separately.
    pub fn acquire(self, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent) + Sync) -> Result<SaneScan, ScanError> {
        self.acquire_in(&std::env::temp_dir(), cancelled, report)
    }

    /// Create a unique scan folder under an existing directory chosen by the caller.
    /// `scanimage` writes its pages directly into it. The returned data limits do not
    /// enforce a disk quota. The folder is removed when the scan ends, and the warning or
    /// error names it if that fails; a driver still stopping keeps it until it stops, and
    /// the warning or error says so. One left that way, or by a process that ended first,
    /// may contain document files, and the app deletes it. Choose a directory in which no
    /// other user can rename or replace the scan folder: its pages are read by path, and
    /// only that each is a whole PNG file is checked of what is found there.
    pub fn acquire_in(self, spool_root: &Path, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent) + Sync) -> Result<SaneScan, ScanError> {
        self.acquire_with_in(spool_root, command, cancelled, report)
    }

    /// [`Self::acquire_with_in`] under the process temporary directory.
    #[cfg(test)]
    fn acquire_with(
        self,
        command: impl FnMut() -> std::process::Command,
        cancelled: impl Fn() -> bool,
        report: impl Fn(ScanEvent) + Sync,
    ) -> Result<SaneScan, ScanError> {
        self.acquire_with_in(&std::env::temp_dir(), command, cancelled, report)
    }

    fn acquire_with_in(
        self,
        spool_root: &Path,
        mut command: impl FnMut() -> std::process::Command,
        cancelled: impl Fn() -> bool,
        report: impl Fn(ScanEvent) + Sync,
    ) -> Result<SaneScan, ScanError> {
        let cancelled = super::latched_cancel(cancelled);
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        // Until a driver starts, the lease ends as unused: a scan cancelled before any attempt reached the scanner
        // starts no rest. Once one starts, the feeder's included, it ends as a job does.
        // The driver's own name is reserved as well as a device ID given in its place, so jobs prepared before and
        // after `SaneScanner::with_device_id` still exclude one another; the driver's first, as the other routes do.
        let endpoint = endpoint_key(&self.args);
        let (first, also) = match &endpoint {
            Some(endpoint) => (endpoint.as_str(), Some(self.device.as_str())),
            None => (self.device.as_str(), None),
        };
        let mut lease = Some(guard::lease_with(first, also)?.before_sending());
        let mut notes = Vec::new();
        // Whether the job itself ended cleanly: every page arrived and no stop was asked. What the scan then says of
        // settings it could not confirm is advice about the pages, and starts no rest.
        let mut clean = false;
        let SaneJob { args, glass, feeder, source, deskew, dpi, hardware, device } = self;
        // scanimage says the feeder has no documents only once asked to scan it.
        let result = crate::capabilities::feeder_then_glass(source, |chosen| {
            if lease.is_none() {
                return Err(ScanError::new(ErrorKind::Busy, "The scanner is still stopping."));
            }
            let (args, feeder, deskew, hardware) = match (&glass, chosen) {
                (Some((glass, straightened, kept)), Source::Glass) => (glass.clone(), false, *straightened, kept.clone()),
                _ => (args.clone(), feeder, deskew, hardware.clone()),
            };
            if cancelled() {
                return Err(ScanError::cancelled());
            }
            let attempt = SaneJob { args, glass: None, feeder, source: chosen, deskew, dpi, hardware: hardware.clone(), device: device.clone() };
            let scan = attempt.run_started(spool_root, command(), &cancelled, &report, &mut lease, &mut notes)?;
            // One answer decides both, so a scan that is told it was cancelled never ends as a clean job.
            let stopped = cancelled();
            clean = scan.warning.is_none() && !stopped;
            Ok(confirmed(scan, &hardware, dpi, stopped))
        });
        // A feeder attempt's folder note stays when the glass scan follows it, and keeps the job from ending cleanly.
        clean &= notes.is_empty();
        let result = with_notes(result, notes);
        if let Some(lease) = lease {
            lease.ended(clean && result.is_ok());
        }
        result
    }

    /// [`Self::run_started`] for a test that needs no word of the driver starting.
    #[cfg(test)]
    fn run(self, cmd: std::process::Command, cancelled: impl Fn() -> bool, report: impl Fn(ScanEvent) + Sync) -> Result<SaneScan, ScanError> {
        let mut notes = Vec::new();
        let result = self.run_started(&std::env::temp_dir(), cmd, cancelled, report, &mut None, &mut notes);
        with_notes(result, notes)
    }

    /// Run one attempt in a new folder under `spool_root`, marking the lease sent as soon as the driver starts. What
    /// the app must know of the folder once the attempt ends goes in `notes`, so it reaches the scan's final result.
    fn run_started(
        self,
        spool_root: &Path,
        mut cmd: std::process::Command,
        cancelled: impl Fn() -> bool,
        report: impl Fn(ScanEvent) + Sync,
        lease: &mut Option<guard::Lease>,
        notes: &mut Vec<String>,
    ) -> Result<SaneScan, ScanError> {
        // Every attempt, the glass after an empty feeder included, starts only if the scan is not cancelled by then.
        if cancelled() {
            return Err(ScanError::cancelled());
        }
        let folder = tempfile::Builder::new().prefix("craft-scan-").tempdir_in(spool_root).map_err(|e| e.to_string())?;
        let spool = folder.path().to_path_buf();
        let name = spool.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let limit = if self.feeder { PAGE_LIMIT } else { 1 };
        // The driver runs in the scan folder, where the configuration that inspection and preparation read from the
        // app's own directory would not be found: a relative SANE configuration directory, or the current directory
        // that SANE searches by default. Those are given to this driver alone by their full paths.
        let configured = match cmd.get_envs().find(|(key, _)| *key == "SANE_CONFIG_DIR") {
            Some((_, value)) => value.map(std::ffi::OsStr::to_os_string),
            None => std::env::var_os("SANE_CONFIG_DIR"),
        };
        // A relative one that cannot be given that way is refused here, before the scan starts under another
        // configuration.
        if let Some(dirs) = absolute_config_dirs(configured.as_deref(), std::env::current_dir().ok().as_deref())? {
            cmd.env("SANE_CONFIG_DIR", dirs);
        }
        // Before the driver starts, the folder names the group it will run in, and this process with its start time and
        // process namespace, so another instance, or this app once restarted, can tell whether either still runs
        // (`scan_folder_in_use`). A folder that cannot be named would stay in use for good once this process ended
        // abruptly, so the driver then does not start. From here on, any early end of `run`, a callback's panic
        // included, stops and reaps the driver.
        let marker = spool.join(GROUP_FILE);
        let mark = |group: rustix::process::Pid| {
            let started = super::process::started_at(std::process::id())?.ok_or_else(|| io::Error::other("this process's start time is unknown"))?;
            let space = process_namespace().ok_or_else(|| io::Error::other("this process's namespace or boot ID is unknown"))?;
            fs::write(&marker, format!("{} {} {started} {space}", group.as_raw_nonzero().get(), std::process::id()))
        };
        let mut driver = Driver::spawn_marked(
            cmd.current_dir(spool.as_path())
                .args(&self.args)
                .args(["--format=png", "--progress", "--batch=page-%06d.png"])
                .arg(format!("--batch-count={limit}"))
                .stdout(Stdio::null())
                .stderr(Stdio::piped()),
            mark,
        )?;
        // The driver keeps its folder, so a driver still stopping when the attempt ends keeps it too.
        driver.hold_folder(folder);
        if let Some(active) = lease.as_mut() {
            active.sent();
        }
        driver.lease = Some(lease);
        // This driver sends the scanner a job: killed while it still runs, on any way out of here, a callback's panic
        // included, it leaves a check that the scanner is idle with the device (`Driver::unconfirmed`).
        driver.scanning = true;
        report(ScanEvent::Scanning);
        let mut pipe = driver.child.stderr.take().ok_or("Could not read scan progress.")?;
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
                count_published(spool.as_path(), &mut counted, limit, &report);
                let now = Instant::now();
                if exited.is_none()
                    && let Some(status) = driver.exited()?
                {
                    // A signal ended the driver, and it is not the interrupt a stop here sent: the driver did not
                    // end the scanner's job itself, so the device waits for its check. It is noted now, as the wait
                    // for the pipe may fail.
                    let interrupt = nix::sys::signal::Signal::SIGINT as i32;
                    if std::os::unix::process::ExitStatusExt::signal(&status).is_some_and(|signal| stopping.is_none() || signal != interrupt) {
                        driver.ended_by_signal();
                    }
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
                    if now.duration_since(sent) >= stop_grace() {
                        driver.signal(Signal::KILL)?;
                    }
                } else {
                    if cancelled() {
                        warning = Some("Scan cancelled.".into());
                        kind = Some(ErrorKind::Cancelled);
                    } else if now >= next_check {
                        next_check = now + Duration::from_millis(200);
                        if too_large(spool.as_path()) {
                            warning = Some("The scan reached the data limit.".into());
                            kind = Some(ErrorKind::Limit);
                        }
                    }
                    if warning.is_some() {
                        driver.signal(Signal::INT)?;
                        stopping = Some(now);
                    }
                }
                if n.unwrap_or(0) == 0 {
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        })();
        log.line(&String::from_utf8_lossy(&line), &report);
        count_published(spool.as_path(), &mut counted, limit, &report);
        let recover_spool = supervision.is_err();
        let (success, empty) = match supervision {
            Ok(status) => {
                // Status 7 means an empty feeder only when no page had begun; a page that began and then found no
                // document is a feeder failure, so an automatic scan must not go on to the glass. Nor after an exit
                // that failed with another status than 7: that is the driver's own failure, whatever it said of the
                // feeder before.
                let failed = !status.success() && status.code() != Some(7);
                let empty = log.misfed.is_none() && !failed && (log.empty || status.code() == Some(7));
                if let Some(page) = log.misfed
                    && warning.is_none()
                {
                    warning = Some(format!("The feeder stopped during page {page}: the scanner reported no document."));
                }
                if kind.is_none() {
                    kind = if empty {
                        Some(ErrorKind::FeederEmpty)
                    } else if log.misfed.is_some() {
                        Some(ErrorKind::Other)
                    } else {
                        status.code().and_then(stopped_by).or_else(|| (log.busy && !status.success()).then_some(ErrorKind::Busy))
                    };
                }
                // The scan says how the driver failed, and the pages it kept do not make the job a clean one.
                if warning.is_none() && !empty {
                    warning = log.diagnostic.or_else(|| (!status.success()).then(|| format!("The Linux scanner driver stopped ({status}).")));
                }
                (status.success(), empty)
            }
            Err(error) => {
                let cleanup = after_cleanup(
                    || {
                        let result = driver.signal(Signal::KILL);
                        driver.reap();
                        result
                    },
                    spool.as_path(),
                    &mut counted,
                    limit,
                    &report,
                );
                if kind.is_none() && error.kind() == io::ErrorKind::Interrupted {
                    kind = Some(ErrorKind::Cancelled);
                }
                warning = Some(stop_warning(warning, &error, cleanup));
                // Supervision failed, so the feeder's last word is not the end of the story: this is the
                // supervision's error, never an empty feeder an automatic scan would answer with the glass.
                (false, false)
            }
        };
        let mut result = SaneScan { files: Vec::new(), dpi: f64::from(self.dpi), warning, deskew: self.deskew, source: self.source, check: None };
        // A page whose file is in place is complete, whether or not its completion line was read before a cancel.
        let secured = log.completed.max(counted);
        let last = if !recover_spool && (result.warning.is_some() || !success) { secured.min(limit) } else { limit };
        collect(spool.as_path(), last, secured, &cancelled, &mut result, &mut kind);
        if result.files.len() == PAGE_LIMIT {
            result.warn("The scan reached the page limit.".into());
        }
        // The pipe reached its end after the driver exited. Only a clean success, with nothing stopped, cancelled or
        // warned of by the time its pages are collected, the page limit included, leaves the group alone: otherwise a
        // helper may have closed its pipes and run on, so the driver's drop kills the group before it reaps the
        // leader, the pages kept. A success with no page is no clean end either.
        if success && kind.is_none() && result.warning.is_none() && !result.files.is_empty() {
            driver.drained();
        }
        // A driver killed while it ran, by the stop it did not obey or by the cleanup above, may have left the scanner's
        // job open, and its group's end does not show that the job ended: the device takes no job until the app has
        // checked that it is idle. The scan, or its error, names that check, and so does the refusal of the next job.
        let unconfirmed = driver.unconfirmed();
        // The driver's group is stopped and reaped before its folder is removed. A group still stopping went to the
        // cleanup worker with a share of its folder; the pages were collected from this attempt's own share, and the
        // worker removes the folder once the group has ended.
        drop(pipe);
        notes.extend(match driver.finish() {
            Some(folder) => remove_folder(folder),
            None => Some(format!(
                "The Linux scanner driver is still stopping. Its scan folder {name} is removed once it stops; if that fails, linux_scan::take_unremoved_scan_folders names it. Delete it then from the temporary directory, or the one the app chose: it may contain scanned documents."
            )),
        });
        if result.files.is_empty() {
            let message = result
                .warning
                .unwrap_or_else(|| if empty { "The document feeder is empty.".into() } else { "The Linux scanner driver returned no pages.".into() });
            let error = ScanError::new(kind.unwrap_or(if empty { ErrorKind::FeederEmpty } else { ErrorKind::Other }), message);
            return Err(match &unconfirmed {
                Some(check) => error.with_check(check),
                None => error,
            });
        }
        result.check = unconfirmed;
        Ok(result)
    }
}

/// The `SANE_CONFIG_DIR` to give a driver that runs in another directory than `base`, the app's working directory, so
/// that it reads the configuration SANE reads there; `None` when the value can stay as it is. `value` is the variable
/// as set, directories separated by `:`. SANE searches them, and then its default directories, the current one first,
/// when the variable is unset or its value ends with a separator (the SANE backends' manual pages, under
/// ENVIRONMENT). So each relative directory is made absolute against `base`, and where the defaults are searched,
/// `base` goes in before them. A relative one is an error when `base` is unknown or holds a `:`, which cannot be
/// written into the list; the default search alone is then left as it is.
fn absolute_config_dirs(value: Option<&std::ffi::OsStr>, base: Option<&Path>) -> Result<Option<std::ffi::OsString>, ScanError> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let relative = |entry: &[u8]| !entry.is_empty() && !entry.starts_with(b"/");
    // SANE's manual pages have it search its defaults when the variable is not set or its value ends with a separator.
    // They say no such thing of a value set to nothing, which is left as it is.
    let defaults = value.is_none_or(|value| value.as_bytes().ends_with(b":"));
    let value = value.map_or(&[][..], OsStrExt::as_bytes);
    let listed = value.strip_suffix(b":").unwrap_or(value);
    let entries: Vec<&[u8]> = if listed.is_empty() { Vec::new() } else { listed.split(|&b| b == b':').collect() };
    let any_relative = entries.iter().any(|entry| relative(entry));
    let Some(base) = base.filter(|base| !base.as_os_str().as_bytes().contains(&b':')) else {
        if any_relative {
            return Err(ScanError::new(
                ErrorKind::Unsupported,
                "SANE_CONFIG_DIR names a relative directory, and the app's working directory cannot be given to the Linux scanner driver with it. Use an absolute directory.",
            ));
        }
        return Ok(None);
    };
    if !any_relative && !defaults {
        return Ok(None);
    }
    let mut resolved: Vec<Vec<u8>> = entries
        .into_iter()
        .map(|entry| if relative(entry) { base.join(std::ffi::OsStr::from_bytes(entry)).into_os_string().into_vec() } else { entry.to_vec() })
        .collect();
    if defaults {
        // The app's directory, then the separator that keeps SANE's defaults after it.
        resolved.extend([base.as_os_str().as_bytes().to_vec(), Vec::new()]);
    }
    Ok(Some(std::ffi::OsString::from_vec(resolved.join(&b':'))))
}

/// Add each attempt's notes to the scan's warning, or to its error when no page arrived.
fn with_notes(result: Result<SaneScan, ScanError>, notes: Vec<String>) -> Result<SaneScan, ScanError> {
    notes.into_iter().fold(result, |result, note| match result {
        Ok(mut scan) => {
            scan.warn(note);
            Ok(scan)
        }
        Err(mut error) => {
            error.append_detail(&note);
            Err(error)
        }
    })
}

/// The file in a scan folder that names the process group of the driver writing into it, then the process that ran
/// the scan, when it started, and where those numbers belong (`group owner start namespace`, see [`process_namespace`]).
const GROUP_FILE: &str = ".craft-scan-group";

/// Where this process's process numbers belong: its process namespace, as the system names it (`pid:[…]`), on this
/// boot of this system, named by its boot ID (`pid:[…]@<boot ID>`), if both can be read. A namespace's name alone can
/// be the same on another system sharing the directory.
fn process_namespace() -> Option<String> {
    let space = fs::read_link("/proc/self/ns/pid").ok()?.into_os_string().into_string().ok()?;
    Some(format!("{space}@{}", boot_id()?)).filter(|name| !name.contains(char::is_whitespace))
}

/// The boot ID this process sees. A container may have its own: systemd-nspawn gives each container start a random one.
fn boot_id() -> Option<String> {
    Some(fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?.trim().to_owned())
}

/// Whether a `craft-scan-` folder's marker names another boot ID than the one this process sees now. That folder was
/// written before this system last started, on another system sharing the directory, or in a container with a boot
/// ID of its own, such as one systemd-nspawn runs, whose scan may still be running: this alone does not show that the
/// folder is free. Only an app that knows no other system and no container with its own boot ID uses the directory
/// can take a yes to mean the folder was left before a restart, and delete it though [`scan_folder_in_use`] says it
/// is in use. A folder whose marker is missing or unreadable, or whose boot cannot be compared, says no.
pub fn scan_folder_from_another_boot(folder: &Path) -> bool {
    let named = fs::read_to_string(folder.join(GROUP_FILE)).ok();
    let written = named.as_deref().and_then(|named| named.split_ascii_whitespace().nth(3)).and_then(|space| space.rsplit_once('@'));
    written.zip(boot_id()).is_some_and(|((_, then), now)| !then.is_empty() && then != now)
}

/// Whether a `craft-scan-` folder, such as one another instance of the app, or an earlier run of it, left, may still be
/// in use: the process that ran its scan still runs, as it does until it has collected the pages, or a process of the
/// driver group that wrote into it does, or the folder does not say which they were. Whether they run is asked of the
/// system with an empty signal, which reaches another user's process too, even one a restricted /proc hides: only "no
/// such process" counts as ended, and any other answer as running. Delete a left folder only once this says no; one in
/// use is left in place. The scan's own process is not counted, so within one process, check only folders that no scan
/// of its own is still running in. Process numbers belong to a process namespace on one boot of one system, so a folder
/// a scan wrote into from another namespace, such as another container sharing the directory, from another system, or
/// before this system last started, is always in use: see [`scan_folder_from_another_boot`] for when an app may
/// delete one written before a restart.
pub fn scan_folder_in_use(folder: &Path) -> bool {
    let named = fs::read_to_string(folder.join(GROUP_FILE)).ok();
    let mut fields = named.as_deref().unwrap_or_default().split_ascii_whitespace();
    let (Some(group), Some(owner), Some(started), Some(space)) = (
        fields.next().and_then(|field| field.parse::<i32>().ok()).and_then(rustix::process::Pid::from_raw),
        fields.next().and_then(|field| field.parse::<u32>().ok()),
        fields.next().and_then(|field| field.parse::<u64>().ok()),
        fields.next(),
    ) else {
        return true;
    };
    if process_namespace().is_none_or(|here| here != space) {
        return true;
    }
    // An empty signal says "no such process" only when none matches; denied, the process lives under another user.
    let exists = |test: rustix::io::Result<()>| !matches!(test, Err(rustix::io::Errno::SRCH));
    // The owner is the same process only while it started at the same time, as a number can be reused once it has
    // ended; where /proc does not show when it started, it counts as the same.
    let owner_runs = || {
        rustix::process::Pid::from_raw(owner.try_into().unwrap_or(0)).is_none_or(|pid| exists(rustix::process::test_kill_process(pid)))
            && !super::process::started_at(owner).is_ok_and(|now| now.is_some_and(|now| now != started))
    };
    (owner != std::process::id() && owner_runs()) || exists(rustix::process::test_kill_process_group(group))
}

/// Remove a scan folder, its marker last. A removal that stops part-way, at a file that cannot be deleted or when
/// the process ends, then leaves a folder that still says whose it was, so [`scan_folder_in_use`] can say it is free
/// once those processes have ended: a folder without its marker counts as in use for good.
pub(super) fn close_folder(folder: tempfile::TempDir) -> io::Result<()> {
    let emptied = fs::read_dir(folder.path()).and_then(|entries| {
        for entry in entries {
            let entry = entry?;
            if entry.file_name() == std::ffi::OsStr::new(GROUP_FILE) {
                continue;
            }
            if entry.file_type()?.is_dir() { fs::remove_dir_all(entry.path())? } else { fs::remove_file(entry.path())? }
        }
        Ok(())
    });
    // The folder is removed here, step by step, so what is left of it stays, marker included.
    let path = folder.keep();
    emptied?;
    let marker = path.join(GROUP_FILE);
    let named = fs::read(&marker);
    if named.is_ok() {
        fs::remove_file(&marker)?;
    }
    fs::remove_dir(&path).inspect_err(|_| {
        // The folder itself could not be removed, as where the directory above it takes no change: it gets its
        // marker back.
        if let Ok(named) = &named {
            let _ = fs::write(&marker, named);
        }
    })
}

/// Remove a scan's folder. One that remains is named, without the directory above it, so the app can delete it: it
/// may contain scanned documents.
fn remove_folder(folder: tempfile::TempDir) -> Option<String> {
    let name = folder.path().file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    close_folder(folder).err().map(|error| {
        format!("Could not remove the scan folder {name} ({error}). Delete it from the temporary directory, or the one the app chose: it may contain scanned documents.")
    })
}

/// The resolution a PNG page says it has (its `pHYs` chunk, in pixels per metre), in dots per inch on each axis. A zero
/// on either axis says nothing: a driver that did not know the resolution can write it.
fn png_dpi(png: &[u8]) -> Option<(f64, f64)> {
    let mut rest = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    while rest.len() >= 12 {
        let length = u32::from_be_bytes(rest[..4].try_into().ok()?) as usize;
        let kind = &rest[4..8];
        // Checked: where an address has 32 bits, a length near its limit would overflow these sums.
        let end = length.checked_add(8)?;
        let data = rest.get(8..end)?;
        match kind {
            b"pHYs" if data.len() == 9 && data[8] == 1 => {
                let axis = |at: usize| {
                    data.get(at..at + 4)
                        .and_then(|b| b.try_into().ok())
                        .map(u32::from_be_bytes)
                        .filter(|&ppm| ppm > 0)
                        .map(|ppm| f64::from(ppm) * 0.0254)
                };
                return axis(0).zip(axis(4));
            }
            // The density comes before the image data, if at all.
            b"pHYs" | b"IDAT" | b"IEND" => return None,
            _ => rest = rest.get(end.checked_add(4)?..)?,
        }
    }
    None
}

/// Only the files from this job describe its effective hardware resolution.
/// A new driver process could report settings for a different scan.
/// The density is the one the driver wrote into each page: a driver that writes every page with the resolution it
/// read when the job started would not show a change made at the scanner between sheets, which nothing here sees.
fn confirmed(mut scan: SaneScan, hardware: &Hardware, asked: u32, cancelled: bool) -> SaneScan {
    if cancelled && scan.warning.as_deref() != Some(ScanError::cancelled().message()) {
        scan.warn(ScanError::cancelled().message().to_owned());
    }
    if !hardware.dpi.is_empty() {
        let one = (hardware.dpi.len() == 1)
            .then(|| {
                let mut pages = scan.files.iter().map(|(_, page)| png_dpi(page));
                let (first, y) = pages.next()??;
                ((first - y).abs() <= 0.5 && pages.all(|p| p.is_some_and(|(x, y)| (x - first).abs() <= 0.5 && (y - first).abs() <= 0.5)))
                    .then_some(first)
            })
            .flatten();
        match one {
            Some(got) if (got - f64::from(asked)).abs() <= options::printed_error(got).max(0.5) => scan.dpi = f64::from(asked),
            Some(got) => {
                scan.dpi = got.round();
                scan.warn(format!("The scanner's own resolution setting gave {} dpi, not the chosen {asked} dpi.", got.round()));
            }
            None => {
                scan.dpi = 0.0;
                scan.warn("The Linux scanner driver could not confirm the resolution the pages were scanned at.".into());
            }
        }
    }
    if hardware.deskew.is_some() {
        scan.deskew = Deskew::Unconfirmed;
        scan.warn("The Linux scanner driver could not confirm whether it straightened the pages.".into());
    }
    // The device may have changed these since the job was prepared, and they are not read back from the pages.
    if hardware.source {
        scan.source = Source::DeviceDefault;
        scan.warn("The scanner sets its own source, so which source the pages came from is not confirmed.".into());
    }
    if hardware.colour {
        scan.warn("The scanner sets its own colour mode, so the pages' colour is not confirmed.".into());
    }
    if hardware.size {
        scan.warn("The scanner sets its own scan size, so it is not confirmed that the pages cover the selected paper.".into());
    }
    scan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The smallest whole PNG file: one grey pixel.
    const WHOLE_PNG: &[u8] = b"\x89\x50\x4e\x47\x0d\x0a\x1a\x0a\x00\x00\x00\x0d\x49\x48\x44\x52\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00\x3a\x7e\x9b\x55\x00\x00\x00\x0a\x49\x44\x41\x54\x78\xda\x63\x60\x00\x00\x00\x02\x00\x01\xe5\x27\xde\xfc\x00\x00\x00\x00\x49\x45\x4e\x44\xae\x42\x60\x82";

    #[test]
    fn a_page_is_taken_only_when_its_chunks_make_a_whole_png_file() {
        let folder = tempfile::tempdir().unwrap();
        let page = folder.path().join(page_name(1));
        let taken = |bytes: &[u8]| {
            fs::write(&page, bytes).unwrap();
            read_page(&page, PAGE_BYTES).is_ok_and(|read| read.is_some())
        };
        assert!(taken(WHOLE_PNG));
        // The signature and the end chunk alone, as a file with no image has them.
        assert!(!taken(b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\xaeB\x60\x82"));
        // One byte of the image data changed: its chunk's checksum no longer answers.
        let mut damaged = WHOLE_PNG.to_vec();
        let last_of_image = damaged.len() - 12 - 4 - 1;
        damaged[last_of_image] ^= 1;
        assert!(!taken(&damaged));
        // Cut short, and with bytes after its end chunk.
        assert!(!taken(&WHOLE_PNG[..WHOLE_PNG.len() - 1]));
        assert!(!taken(&[WHOLE_PNG, &[0]].concat()));
    }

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
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "(sleep 0.25; echo 'scanimage: feeder fault' >&2) & exit 0"]);
        assert!(job.acquire_with(once(cmd), || false, |_| {}).err().unwrap().message().contains("feeder fault"));
    }

    #[test]
    fn a_page_over_the_limit_is_the_reason_even_when_the_feeder_then_ran_out() {
        // The driver delivered a page and then said the feeder was empty: the page's own failure is the scan's.
        assert_eq!(page_failure(Some(ErrorKind::FeederEmpty), ErrorKind::Limit), ErrorKind::Limit);
        assert_eq!(page_failure(None, ErrorKind::Limit), ErrorKind::Limit);
        // A jam or a cancellation that stopped the driver stays the reason.
        assert_eq!(page_failure(Some(ErrorKind::PaperJam), ErrorKind::Limit), ErrorKind::PaperJam);
        assert_eq!(page_failure(Some(ErrorKind::Cancelled), ErrorKind::Other), ErrorKind::Cancelled);
        // So an automatic scan keeps the feeder's error instead of scanning the glass.
        let mut glass = false;
        let result: Result<(), ScanError> = crate::capabilities::feeder_then_glass(Source::Auto, |chosen| {
            glass |= chosen == Source::Glass;
            Err(ScanError::new(page_failure(Some(ErrorKind::FeederEmpty), ErrorKind::Limit), "The scan reached the data limit."))
        });
        assert_eq!(result.unwrap_err().kind(), ErrorKind::Limit);
        assert!(!glass, "a page over the limit is not a reason to scan the glass");
    }

    #[test]
    fn a_panicking_progress_callback_leaves_no_driver_running() {
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let marks = tempfile::tempdir().unwrap();
        let pid_file = marks.path().join("driver.pid");
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.env("DRIVER_PID", &pid_file).args(["-c", "echo $$ > \"$DRIVER_PID.part\" && mv \"$DRIVER_PID.part\" \"$DRIVER_PID\"; exec sleep 60"]);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job.acquire_with(
                once(cmd),
                || false,
                |_| {
                    // Wait for the driver to say it runs (a handshake, capped), then fail as a host's callback might.
                    for _ in 0..500 {
                        if pid_file.exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    panic!("the host's progress callback failed");
                },
            )
        }));
        assert!(unwound.is_err(), "the callback's panic reaches the caller");
        let pid = fs::read_to_string(&pid_file).expect("the driver started").trim().to_owned();
        // A process that was killed but not reaped still has its /proc entry.
        assert!(!Path::new("/proc").join(&pid).exists(), "driver {pid} is still running or was not reaped");
    }

    #[test]
    fn a_device_whose_job_failed_is_not_sent_another_at_once() {
        let device = format!("sane-test-{}", line!());
        let failing = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo 'scanimage: sane_start: Device busy' >&2; exit 1"]);
        let first = failing.acquire_with(once(cmd), || false, |_| {});
        assert!(first.as_ref().map_or(true, |scan| scan.warning.is_some()), "the first job must not end cleanly");
        let marker = tempfile::tempdir().unwrap();
        let marking = |path: &Path| {
            let mut cmd = std::process::Command::new("/bin/sh");
            // The path goes in as data, not shell source, so any temporary folder name works.
            cmd.env("STARTED", path).args(["-c", "touch \"$STARTED\""]);
            cmd
        };
        // The marker's absence below means something only if the command leaves it when it runs.
        let control = marker.path().join("control");
        assert!(marking(&control).status().unwrap().success() && control.exists(), "the marker command does not work here");
        let started = marker.path().join("started");
        let second = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device,
        };
        let refused = second.acquire_with(once(marking(&started)), || false, |_| {}).err().expect("the second job is refused");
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
                hardware: Hardware::default(),
                device: format!("sane-test-{}-{status}", line!()),
            };
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c").arg(format!("echo 'scanimage: sane_start: the driver stopped' >&2; exit {status}"));
            let error = job.acquire_with(once(cmd), || false, |_| {}).err().expect("no page arrived");
            assert_eq!(error.kind(), kind, "exit {status}: {error}");
        }
    }

    #[test]
    fn a_scanner_another_program_took_is_busy_and_other_failures_are_not() {
        for (message, kind) in [
            ("scanimage: open of device test:0 failed: Device busy", ErrorKind::Busy),
            ("scanimage: open of device test:0 failed: Invalid argument", ErrorKind::Other),
        ] {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.env("MESSAGE", message).args(["-c", r#"echo "$MESSAGE" >&2; exit 1"#]);
            let job = SaneJob {
                args: vec![],
                glass: None,
                feeder: false,
                source: Source::Glass,
                deskew: Deskew::NotAsked,
                dpi: 300,
                hardware: Hardware::default(),
                device: format!("sane-test-{}-{kind:?}", line!()),
            };
            let Err(error) = job.acquire_with(once(cmd), || false, |_| {}) else { panic!("{message}: a scan was returned") };
            assert_eq!(error.kind(), kind, "{message}: {error}");
        }
    }

    #[test]
    fn one_cancel_stays_latched_while_hardware_settings_are_unknown() {
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware { dpi: vec!["--resolution"], deskew: Some("--swdeskew".into()), ..Hardware::default() },
            device: format!("cancel-hardware-{}", line!()),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", r"printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"]);
        let ready = std::sync::atomic::AtomicBool::new(false);
        let seen = std::cell::Cell::new(false);
        let scan = job
            .acquire_with(
                once(cmd),
                || {
                    if !ready.load(std::sync::atomic::Ordering::Acquire) {
                        return false;
                    }
                    assert!(!seen.replace(true), "callback queried after cancellation");
                    true
                },
                |event| {
                    if matches!(event, ScanEvent::ImagesScanned(_)) {
                        ready.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
            )
            .unwrap();
        assert!(seen.get());
        assert_eq!(scan.files.len(), 1);
        assert_eq!(scan.dpi, 0.);
        assert_eq!(scan.deskew, Deskew::Unconfirmed);
        assert!(scan.warning.unwrap().contains("cancelled"));
    }

    #[test]
    fn a_scan_cancelled_before_its_driver_starts_leaves_the_device_free() {
        let device = format!("sane-test-{}", line!());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        // Not cancelled when the scan is asked for; cancelled by the time its one attempt would start the driver.
        let asked = std::cell::Cell::new(0);
        let cancelled = || {
            asked.set(asked.get() + 1);
            asked.get() > 1
        };
        let started = std::sync::atomic::AtomicBool::new(false);
        let cmd = || {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.args(["-c", "exit 0"]);
            cmd
        };
        let error = job.acquire_with(cmd, cancelled, |_| started.store(true, std::sync::atomic::Ordering::Release)).err().expect("a cancelled scan");
        assert_eq!(error.kind(), ErrorKind::Cancelled, "{error}");
        assert!(!started.load(std::sync::atomic::Ordering::Acquire), "the driver was started after the cancel");
        let next = guard::lease(&device);
        assert!(next.is_ok(), "a scan that never reached the scanner made it rest: {:?}", next.err());
        next.unwrap().unused();
    }

    #[test]
    fn an_attempt_cancelled_before_it_starts_launches_no_scan() {
        // As the glass after an empty feeder would be, if the scan was cancelled between the two.
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "exit 0"]);
        let job = SaneJob {
            args: vec!["--source=Flatbed".into()],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        // `run` reports `Scanning` as soon as it has started the driver.
        let started = std::sync::atomic::AtomicBool::new(false);
        let Err(cancelled) = job.run(cmd, || true, |_| started.store(true, std::sync::atomic::Ordering::Release)) else {
            panic!("a cancelled attempt returned a scan")
        };
        assert_eq!(cancelled.kind(), ErrorKind::Cancelled, "{cancelled}");
        assert!(!started.load(std::sync::atomic::Ordering::Acquire), "the driver was started after the cancel");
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
            // The log's path goes in as data (`RUN_LOG`), not shell source, so any temporary folder name works.
            let script = format!(
                r#"echo "$1" >> "$RUN_LOG"
                if [ "$1" = --source=ADF ] && [ {feeder_status} != 0 ]; then echo 'scanimage: sane_start: the feeder stopped' >&2; exit {feeder_status}; fi
                printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
                echo 'Scanned page 1. (scanner status = 0)' >&2"#
            );
            let job = SaneJob {
                args: vec!["--source=ADF".into()],
                glass: Some((vec!["--source=Flatbed".into()], Deskew::StillOn, Hardware::default())),
                feeder: true,
                source: asked,
                deskew: Deskew::Unavailable,
                dpi: 300,
                hardware: Hardware::default(),
                device: format!("sane-test-{}-{feeder_status}", line!()),
            };
            let command = || {
                let mut cmd = std::process::Command::new("/bin/sh");
                cmd.env("RUN_LOG", &log).arg("-c").arg(&script).arg("scanimage");
                cmd
            };
            let result = job.acquire_with(command, || false, |_| {});
            assert_eq!(result.as_ref().map_or(0, |scan| scan.files.len()), pages, "feeder exit {feeder_status}");
            match result {
                Ok(scan) => {
                    assert_eq!(scan.source, scanned, "feeder exit {feeder_status}");
                    // Each source reports what its own driver said of deskew: here the glass's kept it on.
                    let deskew = if scanned == Source::Glass { Deskew::StillOn } else { Deskew::Unavailable };
                    assert_eq!(scan.deskew, deskew, "feeder exit {feeder_status}");
                }
                Err(e) => assert!(pages == 0 && e.kind() == ErrorKind::PaperJam, "a jam is the scan's error: {e}"),
            }
            assert_eq!(std::fs::read_to_string(&log).unwrap(), runs);
        }
    }

    #[test]
    fn an_automatic_scan_keeps_the_feeder_error_when_a_started_page_finds_no_document() {
        let marker = tempfile::tempdir().unwrap();
        let log = marker.path().join("runs");
        // The feeder's page begins, then its read reports no documents and scanimage exits 7 without the page.
        let script = r#"echo "$1" >> "$RUN_LOG"
            if [ "$1" = --source=ADF ]; then
                echo 'Scanning page 1' >&2
                echo 'scanimage: sane_read: Document feeder out of documents' >&2
                echo 'Scanned page 1. (scanner status = 7)' >&2
                exit 7
            fi
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
            echo 'Scanned page 1. (scanner status = 0)' >&2"#;
        let job = SaneJob {
            args: vec!["--source=ADF".into()],
            glass: Some((vec!["--source=Flatbed".into()], Deskew::StillOn, Hardware::default())),
            feeder: true,
            source: Source::Auto,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let command = || {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.env("RUN_LOG", &log).arg("-c").arg(script).arg("scanimage");
            cmd
        };
        let error = job.acquire_with(command, || false, |_| {}).err().expect("the feeder failed");
        assert_ne!(error.kind(), ErrorKind::FeederEmpty, "{error}");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "--source=ADF\n", "the glass was scanned after a feeder failure");
    }

    #[test]
    fn cancelling_after_driver_exit_keeps_the_completed_page() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = AtomicBool::new(false);
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
            echo 'Scanned page 1. (scanner status = 0)' >&2
            (until [ ! -e /proc/$$ ] || grep -q ") Z " /proc/$$/stat 2>/dev/null; do sleep 0.01; done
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
            hardware: Hardware::default(),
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
    fn a_feeder_whose_progress_pipe_never_closes_is_not_an_empty_feeder() {
        // The driver says the feeder is out of documents and exits 7, but a helper keeps its stderr open, so the
        // progress pipe never ends. That supervision error is the answer; no glass scan follows it.
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo 'scanimage: sane_start: Document feeder out of documents' >&2; (exec sleep 10) & exit 7"]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let Err(error) = job.run(cmd, || false, |_| {}) else { panic!("a scan with no pages was returned") };
        assert_ne!(error.kind(), ErrorKind::FeederEmpty, "{error}");
        assert!(error.message().contains("progress pipe"), "{error}");
    }

    #[test]
    fn a_callback_panic_after_the_driver_exits_still_stops_the_helper_holding_its_pipe() {
        let marks = tempfile::tempdir().unwrap();
        let helper_pid = marks.path().join("helper.pid");
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver starts a helper that keeps its stderr, then exits. Once the driver has exited, the helper records its
        // own process id and reports a second page; the host's callback fails on that report.
        cmd.env("HELPER_PID", &helper_pid).args([
            "-c",
            r#"
            (until [ ! -e /proc/$$ ] || grep -q ") Z " /proc/$$/stat 2>/dev/null; do sleep 0.01; done
             exec /bin/sh -c 'echo $$ > "$HELPER_PID.part" && mv "$HELPER_PID.part" "$HELPER_PID"; echo "Scanning page 2" >&2; exec sleep 30') &
        "#,
        ]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job.acquire_with(
                once(cmd),
                || false,
                |event| {
                    if matches!(event, ScanEvent::SanePage { page: 2, .. }) {
                        panic!("the host's progress callback failed");
                    }
                },
            )
        }));
        assert!(unwound.is_err(), "the callback's panic reaches the caller");
        let pid = fs::read_to_string(&helper_pid).expect("the helper started").trim().to_owned();
        // The killed helper's parent is gone, so the system reaps it; wait for that, a bounded number of times.
        let stat = Path::new("/proc").join(&pid).join("stat");
        let running = || fs::read_to_string(&stat).is_ok_and(|s| s.rsplit(')').next().is_some_and(|rest| !rest.trim_start().starts_with('Z')));
        for _ in 0..200 {
            if !running() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let still = running();
        if still && let Some(helper) = pid.parse().ok().and_then(rustix::process::Pid::from_raw) {
            // A failing run does not leave the helper behind.
            let _ = rustix::process::kill_process(helper, Signal::KILL);
        }
        assert!(!still, "helper {pid} still runs after its driver's job unwound");
    }

    /// A scan of one page whose PNG says `density` pixels per metre on both axes, or nothing of its density.
    fn scanned(density: Option<u32>) -> SaneScan {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        if let Some(ppm) = density {
            png.extend(9u32.to_be_bytes());
            png.extend(b"pHYs");
            png.extend(ppm.to_be_bytes());
            png.extend(ppm.to_be_bytes());
            png.extend([1, 0, 0, 0, 0]);
        }
        png.extend(0u32.to_be_bytes());
        png.extend(b"IEND\xaeB\x60\x82");
        SaneScan {
            files: vec![("page-000001.png".into(), png)],
            dpi: 300.0,
            warning: None,
            deskew: Deskew::NotAsked,
            source: Source::Glass,
            check: None,
        }
    }

    #[test]
    fn a_relative_sane_configuration_directory_still_names_the_apps_directory_from_the_scan_folder() {
        let base = Path::new("/srv/app");
        let given = |value: &str, base: &Path| absolute_config_dirs(Some(std::ffi::OsStr::new(value)), Some(base));
        let dirs = given("./sane:/etc/sane.d:", base).unwrap().expect("a relative entry is resolved");
        let entries: Vec<_> = dirs.to_str().unwrap().split(':').collect();
        assert!(Path::new(entries[0]).starts_with(base), "the relative directory was left relative: {dirs:?}");
        // Absolute entries are kept as they are. The closing separator has SANE search its defaults, the current
        // directory first: the app's own goes in before them.
        assert_eq!(entries[1..], ["/etc/sane.d", "/srv/app", ""]);
        assert!(given("/etc/sane.d", base).unwrap().is_none(), "a list of absolute directories alone was changed");
        // A value set to nothing is not one SANE's manual pages give the default directories to.
        assert!(given("", base).unwrap().is_none(), "a value set to nothing was given directories");
        // A working directory that cannot be written into the list refuses the scan rather than leave the entry relative.
        assert!(given("./sane", Path::new("/srv/a:b")).is_err());
        assert!(given("/etc/sane.d:", Path::new("/srv/a:b")).unwrap().is_none(), "the default search alone refused the scan");
    }

    #[test]
    fn a_driver_in_the_scan_folder_reads_the_apps_directory_first_when_no_configuration_directory_is_set() {
        let out = tempfile::tempdir().unwrap();
        let seen = out.path().join("dirs");
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver records the directories it was given, then delivers its page.
        cmd.env_remove("SANE_CONFIG_DIR").env("SEEN", &seen).args([
            "-c",
            r#"printf '%s' "$SANE_CONFIG_DIR" > "$SEEN"; printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"#,
        ]);
        job.acquire_with(once(cmd), || false, |_| {}).expect("the scan");
        let dirs = fs::read_to_string(&seen).unwrap();
        let (first, rest) = dirs.split_once(':').unwrap_or((&dirs, "none"));
        // SANE's default search starts in the current directory, which for inspection and preparation was this one.
        assert_eq!(Path::new(first), std::env::current_dir().unwrap(), "the driver was given {dirs:?}");
        assert_eq!(rest, "", "SANE's own directories no longer follow: {dirs:?}");
    }

    #[test]
    fn a_left_folder_is_in_use_while_its_owner_or_driver_group_runs_or_cannot_be_told() {
        use std::os::unix::process::CommandExt;
        let folder = tempfile::tempdir().unwrap();
        assert!(scan_folder_in_use(folder.path()), "a folder that names no group counted as free");
        // Stand-ins that end when the test closes their input: a driver group, its own leader, and another instance of
        // the app that ran a scan.
        let stand_in = || std::process::Command::new("/bin/cat").process_group(0).stdin(Stdio::piped()).spawn().unwrap();
        let end = |mut process: std::process::Child| {
            drop(process.stdin.take());
            let _ = process.wait();
        };
        let name_in = |group: u32, owner: u32, space: &str| {
            let started = super::super::process::started_at(owner).unwrap().unwrap();
            fs::write(folder.path().join(GROUP_FILE), format!("{group} {owner} {started} {space}")).unwrap();
        };
        let here = process_namespace().unwrap();
        let name = |group: u32, owner: u32| name_in(group, owner, &here);
        // This process ran the scan, so only the driver group counts.
        let group = stand_in();
        name(group.id(), std::process::id());
        let running = scan_folder_in_use(folder.path());
        let ended_group = group.id();
        end(group);
        assert!(running, "the folder counted as free while its driver group ran");
        assert!(!scan_folder_in_use(folder.path()), "the folder stayed in use after its driver group ended");
        // Another instance ran it, and has not collected its pages, though its driver group has ended.
        let owner = stand_in();
        name(ended_group, owner.id());
        let collecting = scan_folder_in_use(folder.path());
        end(owner);
        assert!(collecting, "the folder counted as free while the instance that ran its scan still ran");
        assert!(!scan_folder_in_use(folder.path()), "the folder stayed in use after its owner and driver group ended");
        // The same numbers from another process namespace, as another container sharing the directory, say nothing here.
        assert!(!scan_folder_from_another_boot(folder.path()), "a folder written on this boot counted as another boot's");
        name_in(ended_group, std::process::id(), "pid:[1]");
        assert!(scan_folder_in_use(folder.path()), "a folder named from another process namespace counted as free");
        assert!(!scan_folder_from_another_boot(folder.path()), "a folder whose boot is unknown counted as another boot's");
        // The same namespace's name on another system, or before this one last started, says nothing here either, but
        // the folder is known to come from another boot.
        let (space, _) = here.split_once('@').unwrap();
        name_in(ended_group, std::process::id(), &format!("{space}@00000000-0000-0000-0000-000000000000"));
        assert!(scan_folder_in_use(folder.path()), "a folder named from another boot or system counted as free");
        assert!(scan_folder_from_another_boot(folder.path()), "a folder written on another boot was not told apart");
    }

    #[test]
    fn a_folder_another_users_hidden_scan_uses_is_in_use() {
        // Needs two processes of another user that /proc hides (`hidepid=2`), named in CRAFT_SCANNER_HIDDEN_PIDS as
        // "<running group leader> <ended>"; the WSL script for the hidepid checks sets them up.
        let pids = std::env::var("CRAFT_SCANNER_HIDDEN_PIDS").ok();
        let mut named = pids.as_deref().unwrap_or_default().split_ascii_whitespace().map(|pid| pid.parse::<u32>().ok());
        let (Some(Some(running)), Some(Some(ended))) = (named.next(), named.next()) else {
            craft_testkit::skip::skip("CRAFT_SCANNER_HIDDEN_PIDS names no hidden processes of another user", craft_testkit::skip::REQUIRED_VAR);
            return;
        };
        assert!(
            !Path::new("/proc").join(running.to_string()).exists(),
            "missing prerequisite: /proc shows process {running} (mount it with hidepid=2)"
        );
        let folder = tempfile::tempdir().unwrap();
        let here = process_namespace().unwrap();
        // The hidden process ran the scan and leads its driver group; /proc cannot say when it started.
        let name = |pid: u32| fs::write(folder.path().join(GROUP_FILE), format!("{pid} {pid} 0 {here}")).unwrap();
        name(running);
        assert!(scan_folder_in_use(folder.path()), "a folder another user's hidden scan uses counted as free");
        name(ended);
        assert!(!scan_folder_in_use(folder.path()), "a folder stayed in use after another user's hidden scan ended");
    }

    #[test]
    fn a_scan_folder_whose_removal_stops_part_way_keeps_its_marker() {
        use std::os::unix::fs::PermissionsExt;
        // A memory file system lists a folder in the order its entries were made, or the reverse, so with the marker
        // made first and then last, one of the two removals meets it before the page that cannot be deleted.
        // Where there is none this test can write into, the temporary directory stands in.
        let memory = Path::new("/dev/shm");
        let parent = Some(memory).filter(|dir| tempfile::Builder::new().tempdir_in(dir).is_ok()).map_or_else(std::env::temp_dir, Path::to_path_buf);
        for marker_first in [true, false] {
            let folder = tempfile::Builder::new().prefix("craft-scan-").tempdir_in(&parent).unwrap();
            let path = folder.path().to_path_buf();
            let mark = || fs::write(path.join(GROUP_FILE), "1 1 0 x").unwrap();
            if marker_first {
                mark();
            }
            // A page in a directory that takes no change cannot be deleted.
            let locked = path.join("locked");
            fs::create_dir(&locked).unwrap();
            fs::write(locked.join(page_name(1)), WHOLE_PNG).unwrap();
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
            if !marker_first {
                mark();
            }
            if close_folder(folder).is_ok() {
                // Whoever may delete from any directory, as root may, has nothing left to check, or to restore.
                let _ = craft_testkit::skip::skip("this user can delete from a directory it may not write", craft_testkit::skip::REQUIRED_VAR);
                return;
            }
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
            let marked = path.join(GROUP_FILE).exists();
            fs::remove_dir_all(&path).unwrap();
            assert!(marked, "a folder left with a page in it no longer says whose it was (marker made first: {marker_first})");
        }
    }

    #[test]
    fn a_scan_folder_that_cannot_itself_be_removed_gets_its_marker_back() {
        use std::os::unix::fs::PermissionsExt;
        // The directory above takes no change, so the scan folder's contents can be deleted and the folder cannot.
        let above = tempfile::tempdir().unwrap();
        let folder = tempfile::Builder::new().prefix("craft-scan-").tempdir_in(above.path()).unwrap();
        let path = folder.path().to_path_buf();
        fs::write(path.join(GROUP_FILE), "1 1 0 x").unwrap();
        fs::write(path.join(page_name(1)), WHOLE_PNG).unwrap();
        fs::set_permissions(above.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let removed = close_folder(folder);
        fs::set_permissions(above.path(), fs::Permissions::from_mode(0o700)).unwrap();
        if removed.is_ok() {
            // Whoever may delete from any directory, as root may, has nothing left to check.
            let _ = craft_testkit::skip::skip("this user can delete from a directory it may not write", craft_testkit::skip::REQUIRED_VAR);
            return;
        }
        assert!(!path.join(page_name(1)).exists(), "the page was left though it could be deleted");
        assert_eq!(fs::read_to_string(path.join(GROUP_FILE)).ok().as_deref(), Some("1 1 0 x"), "a folder left in place no longer says whose it was");
    }

    #[test]
    fn png_density_cannot_confirm_a_separate_y_axis() {
        let hardware = Hardware { dpi: vec!["--resolution", "--y-resolution"], ..Hardware::default() };
        let scan = confirmed(scanned(Some(11811)), &hardware, 300, false);
        assert!(scan.dpi == 0.0 && scan.warning.is_some());
    }

    #[test]
    fn supervision_and_cleanup_keep_the_original_stop_reason() {
        for why in ["Scan cancelled.", "The scan reached the data limit."] {
            let warning = stop_warning(Some(why.into()), &io::Error::other("lost pipe"), Err(io::Error::other("stop denied")));
            assert!(warning.starts_with(why) && warning.contains("lost pipe") && warning.contains("stop denied"));
        }
    }

    #[test]
    fn cancelling_confirmation_keeps_the_page_and_says_why() {
        let hardware = Hardware { dpi: vec!["--resolution"], ..Hardware::default() };
        let scan = confirmed(scanned(None), &hardware, 300, true);
        assert!(!scan.files.is_empty() && scan.warning.is_some_and(|w| w.contains(ScanError::cancelled().message())));
    }

    #[test]
    fn a_resolution_the_device_changed_before_the_scan_is_reported_as_scanned() {
        let hardware = Hardware { dpi: vec!["--resolution"], ..Hardware::default() };
        // The pages say 600 dpi (23622 pixels per metre): that is what is reported, and said.
        let scan = confirmed(scanned(Some(23622)), &hardware, 300, false);
        assert!((scan.dpi - 600.0).abs() < 1.0, "the prepared resolution was reported for pages scanned at 600 dpi: {}", scan.dpi);
        assert!(scan.warning.is_some_and(|w| w.contains("600 dpi")));
        let mut mixed = scanned(Some(11811));
        mixed.files.extend(scanned(Some(23622)).files);
        let conflict = confirmed(mixed, &hardware, 300, false);
        assert!(conflict.dpi == 0.0 && conflict.warning.is_some());
        let unknown = confirmed(scanned(None), &hardware, 300, false);
        assert!(unknown.dpi == 0.0 && unknown.warning.is_some(), "an unconfirmed resolution was reported: {}", unknown.dpi);
        // Unchanged: as chosen, and nothing said.
        let same = confirmed(scanned(Some(11811)), &hardware, 300, false);
        assert!(same.dpi == 300.0 && same.warning.is_none(), "{} {:?}", same.dpi, same.warning);
        // A driver with an option for one axis only: the pages show both axes, as they do for the one option.
        let one_axis = Hardware { dpi: vec!["--x-resolution"], ..Hardware::default() };
        let other = confirmed(scanned(Some(23622)), &one_axis, 300, false);
        assert!((other.dpi - 600.0).abs() < 1.0 && other.warning.is_some(), "{} {:?}", other.dpi, other.warning);
    }

    #[test]
    fn hardware_straightening_without_job_evidence_remains_unconfirmed() {
        let hardware = Hardware { deskew: Some("--swdeskew".into()), ..Hardware::default() };
        for prior in [Deskew::StillOn, Deskew::NotAsked, Deskew::Accepted] {
            let mut scan = scanned(None);
            scan.deskew = prior;
            let actual = confirmed(scan, &hardware, 300, false);
            assert_eq!(actual.deskew, Deskew::Unconfirmed);
            assert!(actual.warning.is_some());
        }
    }

    #[test]
    fn a_source_colour_or_size_the_device_sets_itself_is_reported_unconfirmed() {
        for hardware in [
            Hardware { source: true, ..Hardware::default() },
            Hardware { colour: true, ..Hardware::default() },
            Hardware { size: true, ..Hardware::default() },
        ] {
            let actual = confirmed(scanned(None), &hardware, 300, false);
            assert!(actual.warning.is_some(), "{hardware:?}");
            assert_eq!(actual.source == Source::DeviceDefault, hardware.source, "{hardware:?}");
        }
        assert!(confirmed(scanned(None), &Hardware::default(), 300, false).warning.is_none());
    }

    #[test]
    fn a_note_on_settings_the_scan_could_not_confirm_does_not_make_the_device_rest() {
        for (n, hardware) in [
            Hardware { source: true, ..Hardware::default() },
            Hardware { colour: true, ..Hardware::default() },
            Hardware { size: true, ..Hardware::default() },
            Hardware { deskew: Some("--swdeskew".into()), ..Hardware::default() },
        ]
        .into_iter()
        .enumerate()
        {
            let device = format!("sane-test-{}-{n}", line!());
            let job = SaneJob {
                args: vec![],
                glass: None,
                feeder: false,
                source: Source::Glass,
                deskew: Deskew::NotAsked,
                dpi: 300,
                hardware: hardware.clone(),
                device: device.clone(),
            };
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.args(["-c", r"printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"]);
            let scan = job.acquire_with(once(cmd), || false, |_| {}).expect("the scan");
            assert!(scan.warning.is_some(), "{hardware:?}: the note is missing");
            let next = guard::lease(&device);
            assert!(next.is_ok(), "{hardware:?}: a scan that ended cleanly made the device rest: {:?}", next.err());
            next.unwrap().unused();
        }
    }

    #[test]
    fn a_driver_killed_by_a_panic_in_the_apps_callback_leaves_a_check_with_the_device() {
        let device = format!("sane-test-{}", line!());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver runs on until it is stopped.
        cmd.args(["-c", "exec sleep 30"]);
        // The app's callback panics once the driver has started, and the unwind kills the driver while it runs.
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            job.acquire_with(once(cmd), || false, |_| panic!("the app's callback failed")).map(|scan| scan.files.len())
        }));
        assert!(unwound.is_err(), "the callback's panic did not reach the caller");
        let refused = guard::lease(&device).err().expect("the device rests after the scan that unwound");
        assert!(refused.check_before_retry().is_some(), "a driver killed by an unwind while it ran left no check that the scanner is idle");
    }

    #[test]
    fn a_driver_killed_while_it_still_ran_leaves_a_check_that_the_scanner_is_idle() {
        use std::sync::atomic::{AtomicBool, Ordering};
        // Whether the driver ignores the request to stop, so that only the kill after the grace period ends it.
        let stopped = |ignores: bool| {
            TEST_STOP_GRACE.with(|grace| grace.set(if ignores { Duration::from_millis(50) } else { STOP_GRACE }));
            let device = format!("sane-test-{}-{ignores}", line!());
            let job = SaneJob {
                args: vec![],
                glass: None,
                feeder: true,
                source: Source::Feeder,
                deskew: Deskew::Unavailable,
                dpi: 300,
                hardware: Hardware::default(),
                device: device.clone(),
            };
            let mut cmd = std::process::Command::new("/bin/sh");
            // One page arrives and the next begins; the driver then runs on until it is stopped.
            cmd.env("IGNORES", if ignores { "1" } else { "" }).args([
                "-c",
                r#"[ -z "$IGNORES" ] || trap '' INT
                printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
                echo 'Scanned page 1. (scanner status = 0)' >&2
                echo 'Scanning page 2' >&2
                exec sleep 30"#,
            ]);
            let stop = AtomicBool::new(false);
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
                .expect("the completed page is kept");
            TEST_STOP_GRACE.with(|grace| grace.set(STOP_GRACE));
            assert_eq!(scan.files.len(), 1);
            let refused = guard::lease(&device).err().expect("the device rests after a stopped scan");
            (scan.check_before_retry().cloned(), refused.check_before_retry().cloned())
        };
        let (with_scan, with_refusal) = stopped(true);
        assert!(with_scan.is_some(), "the scan names no check though its driver was killed while it ran");
        assert_eq!(with_refusal, with_scan, "the device's next job is not held for that check");
        // A driver that stops when asked ended the scanner's job itself: the rest alone follows.
        assert_eq!(stopped(false), (None, None), "a driver that stopped when asked left a check");
    }

    #[test]
    fn a_driver_a_signal_ended_while_it_scanned_leaves_a_check_that_the_scanner_is_idle() {
        let device = format!("sane-test-{}", line!());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        // One page arrives and the next begins; the driver is then killed, by no stop of this scan's.
        cmd.args([
            "-c",
            r#"printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
                echo 'Scanned page 1. (scanner status = 0)' >&2
                echo 'Scanning page 2' >&2
                kill -9 $$"#,
        ]);
        let scan = job.acquire_with(once(cmd), || false, |_| {}).expect("the completed page is kept");
        assert_eq!(scan.files.len(), 1);
        let refused = guard::lease(&device).err().expect("the device waits for its check");
        assert!(scan.check_before_retry().is_some(), "the scan names no check though a signal ended its driver while it ran");
        assert_eq!(refused.check_before_retry(), scan.check_before_retry(), "the device's next job is not held for that check");
    }

    #[test]
    fn a_driver_another_signal_ended_after_a_stop_was_asked_leaves_a_check_that_the_scanner_is_idle() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let device = format!("sane-test-{}", line!());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        // One page arrives and the next begins. Asked to stop, the driver does not end the job: a kill ends it,
        // long before this scan's own kill would.
        cmd.args([
            "-c",
            r#"trap 'kill -9 $$' INT
                printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
                echo 'Scanned page 1. (scanner status = 0)' >&2
                echo 'Scanning page 2' >&2
                while :; do sleep 0.05; done"#,
        ]);
        let stop = AtomicBool::new(false);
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
            .expect("the completed page is kept");
        assert_eq!(scan.files.len(), 1);
        let refused = guard::lease(&device).err().expect("the device waits for its check");
        assert!(scan.check_before_retry().is_some(), "the scan names no check though a kill ended its driver after the stop");
        assert_eq!(refused.check_before_retry(), scan.check_before_retry(), "the device's next job is not held for that check");
    }

    #[test]
    fn a_driver_that_fails_after_saying_the_feeder_is_empty_still_warns_and_the_device_rests() {
        let device = format!("sane-test-{}", line!());
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.clone(),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        // The feeder's one page arrives, the driver says the feeder is out of documents, and then it fails.
        cmd.args([
            "-c",
            r"printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
            echo 'Scanned page 1. (scanner status = 0)' >&2
            echo 'scanimage: sane_start: Document feeder out of documents' >&2
            exit 1",
        ]);
        let scan = job.acquire_with(once(cmd), || false, |_| {}).expect("the page is kept");
        assert_eq!(scan.files.len(), 1);
        assert!(scan.warning.is_some(), "the driver's failure is not reported");
        let next = guard::lease(&device).err().map(|refused| refused.kind());
        assert_eq!(next, Some(ErrorKind::Resting), "a scan whose driver failed left the device free at once");
    }

    #[test]
    fn a_driver_that_fails_with_no_page_after_saying_the_feeder_is_empty_is_not_an_empty_feeder() {
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args(["-c", "echo 'scanimage: sane_start: Document feeder out of documents' >&2; exit 1"]);
        let failed = job.acquire_with(once(cmd), || false, |_| {}).err().expect("no page arrived");
        // An automatic scan goes on to the glass only for an empty feeder, and this is the driver's failure.
        assert_ne!(failed.kind(), ErrorKind::FeederEmpty, "{failed}");
    }

    #[test]
    fn a_scan_that_reaches_the_page_limit_stops_a_helper_that_closed_its_pipes() {
        let marks = tempfile::tempdir().unwrap();
        let helper_pid = marks.path().join("helper.pid");
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver delivers the most pages a scan keeps, starts a helper in its group with its pipes closed, and exits
        // cleanly.
        cmd.env("HELPER_PID", &helper_pid).args([
            "-c",
            r#"
            i=1
            while [ $i -le 512 ]; do
                printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > "$(printf 'page-%06d.png' $i)"
                echo "Scanned page $i. (scanner status = 0)" >&2
                i=$((i + 1))
            done
            sleep 30 </dev/null >/dev/null 2>&1 & echo $! > "$HELPER_PID.part" && mv "$HELPER_PID.part" "$HELPER_PID"
            exit 0
        "#,
        ]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let scan = job.run(cmd, || false, |_| {}).expect("the pages are kept");
        assert!(scan.warning.is_some_and(|w| w.contains("page limit")), "the page limit went unsaid");
        let pid = fs::read_to_string(&helper_pid).expect("the helper started").trim().to_owned();
        assert!(!super::super::process::tests::still_runs(&pid), "helper {pid} still runs after a scan that reached the page limit");
    }

    #[test]
    fn a_failed_scan_stops_a_helper_that_closed_its_pipes() {
        let marks = tempfile::tempdir().unwrap();
        let helper_pid = marks.path().join("helper.pid");
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver starts a helper in its group with its pipes closed, records it, and fails before a page.
        cmd.env("HELPER_PID", &helper_pid)
            .args(["-c", r#"sleep 30 </dev/null >/dev/null 2>&1 & echo $! > "$HELPER_PID.part" && mv "$HELPER_PID.part" "$HELPER_PID"; exit 1"#]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        assert!(job.run(cmd, || false, |_| {}).is_err(), "a failed scan with no pages was returned");
        let pid = fs::read_to_string(&helper_pid).expect("the helper started").trim().to_owned();
        assert!(!super::super::process::tests::still_runs(&pid), "helper {pid} still runs after its driver failed");
    }

    #[test]
    fn a_cancel_while_the_pages_are_collected_still_stops_a_helper_in_the_drivers_group() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let marks = tempfile::tempdir().unwrap();
        let helper_pid = marks.path().join("helper.pid");
        let stop = AtomicBool::new(false);
        let mut cmd = std::process::Command::new("/bin/sh");
        // The driver delivers a page, starts a helper in its group with its pipes closed, and exits cleanly. Its last
        // progress line has no line end, so it is read only once supervision is over: the caller cancels on it, as the
        // pages are collected.
        cmd.env("HELPER_PID", &helper_pid).args([
            "-c",
            r#"
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
            echo 'Scanned page 1. (scanner status = 0)' >&2
            sleep 30 </dev/null >/dev/null 2>&1 & echo $! > "$HELPER_PID.part" && mv "$HELPER_PID.part" "$HELPER_PID"
            printf 'Scanning page 2' >&2
            exit 0
        "#,
        ]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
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
            .expect("the completed page is kept");
        assert_eq!(scan.files.len(), 1);
        assert_eq!(scan.warning.as_deref(), Some("Scan cancelled."));
        let pid = fs::read_to_string(&helper_pid).expect("the helper started").trim().to_owned();
        assert!(!super::super::process::tests::still_runs(&pid), "helper {pid} still runs after a cancelled scan");
    }

    #[test]
    fn a_second_warning_follows_the_first_as_its_own_sentence() {
        for first in ["Scan cancelled.", "Scan cancelled"] {
            let mut scan = SaneScan {
                files: Vec::new(),
                dpi: 300.0,
                warning: Some(first.into()),
                deskew: Deskew::Unavailable,
                source: Source::Feeder,
                check: None,
            };
            scan.warn("The driver kept straightening on.".into());
            let warning = scan.warning.unwrap_or_default();
            assert!(warning.contains("cancelled. The driver"), "the two warnings are not joined by one period: {warning}");
        }
    }

    #[test]
    fn a_cancel_while_the_pages_are_collected_keeps_them_but_is_not_a_clean_scan() {
        let spool = tempfile::tempdir().unwrap();
        for page in 1..=3 {
            fs::write(spool.path().join(page_name(page)), WHOLE_PNG).unwrap();
        }
        let scan = || SaneScan { files: Vec::new(), dpi: 300.0, warning: None, deskew: Deskew::Unavailable, source: Source::Feeder, check: None };
        // The driver finished cleanly with two pages counted, and supervision saw no cancel; the caller cancels
        // after that, as the pages are collected.
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), PAGE_LIMIT, 2, &|| true, &mut result, &mut kind);
        assert_eq!(result.files.len(), 2, "the completed pages are kept, and none past them is read");
        assert_eq!(kind, Some(ErrorKind::Cancelled));
        assert!(result.warning.as_deref().is_some_and(|w| w.contains("cancelled")), "a cancelled scan was returned as clean");
        // A cancel check that answers yes once, as one that consumes a notification does, is not lost.
        let asked = std::cell::Cell::new(0);
        let once = || {
            asked.set(asked.get() + 1);
            asked.get() == 1
        };
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), PAGE_LIMIT, 2, &once, &mut result, &mut kind);
        assert_eq!((result.files.len(), kind), (2, Some(ErrorKind::Cancelled)), "{:?}", result.warning);
        // Without a cancel, every page in place is read and the scan stays clean.
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), PAGE_LIMIT, 2, &|| false, &mut result, &mut kind);
        assert_eq!(result.files.len(), 3);
        assert!(result.warning.is_none() && kind.is_none());
    }

    #[test]
    fn cleanup_publications_survive_a_cancelled_collection() {
        let spool = tempfile::tempdir().unwrap();
        let mut count = 0;
        after_cleanup(|| fs::write(spool.path().join(page_name(1)), WHOLE_PNG).unwrap(), spool.path(), &mut count, PAGE_LIMIT, &|_| {});
        let mut scan = SaneScan {
            files: vec![],
            dpi: 300.,
            warning: Some("Scan cancelled.".into()),
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            check: None,
        };
        let mut kind = Some(ErrorKind::Cancelled);
        collect(spool.path(), PAGE_LIMIT, count, &|| true, &mut scan, &mut kind);
        assert_eq!(scan.files.len(), 1);
        assert_eq!(kind, Some(ErrorKind::Cancelled));
    }

    #[test]
    fn a_cancel_supervision_recorded_still_bounds_the_pages_collected() {
        // Two pages are in the spool, but the progress log confirms only page 1. The caller's one cancel was spent
        // during supervision, after the driver exited, so the check now answers no.
        let spool = tempfile::tempdir().unwrap();
        for page in 1..=2 {
            fs::write(spool.path().join(page_name(page)), WHOLE_PNG).unwrap();
        }
        let mut result = SaneScan {
            files: Vec::new(),
            dpi: 300.0,
            warning: Some("Scan cancelled.".into()),
            deskew: Deskew::Unavailable,
            source: Source::Feeder,
            check: None,
        };
        let mut kind = Some(ErrorKind::Cancelled);
        collect(spool.path(), PAGE_LIMIT, 1, &|| false, &mut result, &mut kind);
        assert_eq!(result.files.len(), 1, "a page past the driver's count was read after the cancel");
        assert_eq!(kind, Some(ErrorKind::Cancelled));
    }

    #[test]
    fn a_completed_page_that_cannot_be_read_does_not_cost_the_pages_completed_after_it() {
        const PAGE: &[u8] = WHOLE_PNG;
        let scan = || SaneScan { files: Vec::new(), dpi: 300.0, warning: None, deskew: Deskew::Unavailable, source: Source::Feeder, check: None };
        let names = |result: &SaneScan| result.files.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>();
        // Five pages completed: the second was cut short and the fourth is gone.
        let spool = tempfile::tempdir().unwrap();
        for page in [1, 3, 5] {
            fs::write(spool.path().join(page_name(page)), PAGE).unwrap();
        }
        let cut = spool.path().join(page_name(2));
        fs::write(&cut, &PAGE[..10]).unwrap();
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), 5, 5, &|| false, &mut result, &mut kind);
        assert_eq!(names(&result), [page_name(1), page_name(3), page_name(5)], "{:?}", result.warning);
        assert!(kind.is_some() && result.warning.is_some(), "pages were lost from a scan returned as clean");
        // Two pages that fail the same way are said once.
        fs::write(spool.path().join(page_name(4)), &PAGE[..10]).unwrap();
        let said = read_page(&cut, PAGE_BYTES).expect_err("the page is cut short").message().to_owned();
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), 5, 5, &|| false, &mut result, &mut kind);
        assert_eq!(names(&result), [page_name(1), page_name(3), page_name(5)]);
        assert_eq!(result.warning.unwrap_or_default().matches(&said).count(), 1);
        // Past the pages the driver completed, a page that cannot be read still ends the scan.
        let (mut result, mut kind) = (scan(), None);
        collect(spool.path(), PAGE_LIMIT, 1, &|| false, &mut result, &mut kind);
        assert_eq!(names(&result), [page_name(1)]);
    }

    #[test]
    fn a_job_under_a_device_id_still_holds_its_drivers_own_name() {
        let (name, device) = (format!("test-{}", line!()), format!("physical-{}", line!()));
        let own = format!("sane:{name}");
        let job = |device: &str| SaneJob {
            args: vec![format!("--device-name={name}")],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: device.to_owned(),
        };
        let never = || -> std::process::Command { panic!("a driver started beside another job of its device") };
        // A job prepared before the scanner was given a device ID holds the driver's own name, and one prepared after
        // holds the device's: the named job is refused beside either.
        for taken in [&own, &device] {
            let other = guard::lease(taken).unwrap();
            let refused = job(&device).acquire_with(never, || false, |_| {});
            assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy), "the named job ran while {taken} was taken");
            other.unused();
        }
        // And a job without the ID is refused beside the named one, which holds the driver's own name too.
        let named = guard::lease_with(&own, Some(&device)).unwrap();
        let refused = job(&own).acquire_with(never, || false, |_| {});
        assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy), "a job without the device ID ran beside the named one");
        named.unused();
    }

    #[test]
    fn a_png_chunk_that_claims_more_than_its_file_gives_no_resolution() {
        // A chunk of four gigabytes, whose end does not fit an address of 32 bits.
        let mut png = b"\x89PNG\r\n\x1a\n\xff\xff\xff\xfftEXt".to_vec();
        png.extend([0; 16]);
        assert_eq!(png_dpi(&png), None);
    }

    #[test]
    fn missing_completed_page_prevents_glass_fallback() {
        let spool = tempfile::tempdir().unwrap();
        for (completed, expected) in [(0, ErrorKind::FeederEmpty), (1, ErrorKind::Other)] {
            let mut result =
                SaneScan { files: Vec::new(), dpi: 300.0, warning: None, deskew: Deskew::Unavailable, source: Source::Feeder, check: None };
            let mut kind = Some(ErrorKind::FeederEmpty);
            collect(spool.path(), 1, completed, &|| false, &mut result, &mut kind);
            assert_eq!(kind, Some(expected));
            assert_eq!(result.warning.is_some(), completed > 0);
        }
    }

    #[test]
    fn a_cancel_seen_in_collection_turns_an_empty_feeder_into_a_cancel() {
        // The feeder exited empty (status 7) and supervision saw no cancel; the caller's one cancel arrives as the
        // pages are collected. The scan is cancelled, so no glass scan follows; a jam stays the reason.
        let spool = tempfile::tempdir().unwrap();
        for (before, after) in [(ErrorKind::FeederEmpty, ErrorKind::Cancelled), (ErrorKind::PaperJam, ErrorKind::PaperJam)] {
            let mut result =
                SaneScan { files: Vec::new(), dpi: 300.0, warning: None, deskew: Deskew::Unavailable, source: Source::Feeder, check: None };
            let mut kind = Some(before);
            collect(spool.path(), 1, 0, &|| true, &mut result, &mut kind);
            assert_eq!(kind, Some(after), "{before:?}");
            assert!(result.warning.as_deref().is_some_and(|w| w.contains("cancelled")), "{before:?}: {:?}", result.warning);
        }
    }

    #[test]
    fn a_cancel_after_a_page_is_published_keeps_it_though_its_completion_line_was_not_read() {
        // The driver puts page 1 in place but has not printed its completion line; the caller cancels on seeing it.
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            echo 'Scanning page 1' >&2
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png
            exec sleep 30
        "#,
        ]);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: true,
            source: Source::Feeder,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let scan = job
            .run(
                cmd,
                || cancel.load(std::sync::atomic::Ordering::Acquire),
                |event| {
                    if matches!(event, ScanEvent::ImagesScanned(1)) {
                        cancel.store(true, std::sync::atomic::Ordering::Release);
                    }
                },
            )
            .expect("the published page is kept");
        assert_eq!(scan.files.len(), 1);
        assert!(scan.warning.as_deref().is_some_and(|w| w.contains("cancelled")), "{:?}", scan.warning);
    }

    #[test]
    fn a_page_counts_as_scanned_only_once_its_file_is_in_place() {
        // As scanimage can: "Scanned page 1" is printed before the page's file is renamed into place.
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"
            echo 'Scanning page 1' >&2
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374' > page-000001.png.part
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
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let scan = job.acquire_with(once(cmd), || false, |event| events.lock().unwrap().push(event)).unwrap();
        assert_eq!(scan.files.len(), 1);
        // When the page counts against the pipe's "Scanning page 2" depends on timing; publication itself is
        // checked step by step in `a_page_in_its_part_file_or_cut_short_is_not_counted_until_published`.
        let events = events.into_inner().unwrap();
        assert_eq!(events.iter().filter(|e| matches!(e, ScanEvent::ImagesScanned(_))).collect::<Vec<_>>(), [&ScanEvent::ImagesScanned(1)]);
    }

    #[test]
    fn the_driver_writes_under_the_directory_the_caller_chose() {
        let chosen = tempfile::tempdir().unwrap();
        let marks = tempfile::tempdir().unwrap();
        let cwd_file = marks.path().join("cwd");
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.env("CWD_FILE", &cwd_file)
            .args(["-c", r#"pwd -P > "$CWD_FILE"; printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"#]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let scan = job.acquire_with_in(chosen.path(), once(cmd), || false, |_| {}).unwrap();
        assert_eq!(scan.files.len(), 1);
        let ran_in = std::path::PathBuf::from(fs::read_to_string(&cwd_file).unwrap().trim());
        assert!(ran_in.starts_with(chosen.path().canonicalize().unwrap()), "the driver ran in {ran_in:?}");
    }

    #[test]
    fn a_scan_folder_that_cannot_be_removed_is_named_in_the_result() {
        // Root may remove a read-only folder's files, so only another user can make the removal fail.
        if rustix::process::geteuid().is_root()
            && !craft_testkit::skip::skip("running as root, which can remove the read-only folder", craft_testkit::skip::REQUIRED_VAR)
        {
            return;
        }
        let chosen = tempfile::tempdir().unwrap();
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            r#"mkdir kept && touch kept/file && chmod 500 kept; printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"#,
        ]);
        let job = SaneJob {
            args: vec![],
            glass: None,
            feeder: false,
            source: Source::Glass,
            deskew: Deskew::NotAsked,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let scan = job.acquire_with_in(chosen.path(), once(cmd), || false, |_| {}).unwrap();
        let left: Vec<_> = fs::read_dir(chosen.path()).unwrap().map(|entry| entry.unwrap().path()).collect();
        // Let the chosen directory's own cleanup remove what the scan could not.
        for folder in &left {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder.join("kept"), fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert_eq!(scan.files.len(), 1, "the page is kept");
        let [folder] = left.as_slice() else { panic!("one scan folder should remain, found {left:?}") };
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert!(scan.warning.as_deref().is_some_and(|warning| warning.contains(&name)), "the warning names {name}: {:?}", scan.warning);
    }

    #[test]
    fn an_empty_feeders_unremovable_folder_is_named_after_the_glass_scan() {
        // Root may remove a read-only folder's files, so only another user can make the removal fail.
        if rustix::process::geteuid().is_root()
            && !craft_testkit::skip::skip("running as root, which can remove the read-only folder", craft_testkit::skip::REQUIRED_VAR)
        {
            return;
        }
        let chosen = tempfile::tempdir().unwrap();
        // The feeder leaves a folder it cannot have removed and finds no documents; the glass then scans a page.
        let script = r#"if [ "$1" = --source=ADF ]; then
                mkdir kept && touch kept/file && chmod 500 kept
                echo 'scanimage: sane_start: Document feeder out of documents' >&2
                exit 7
            fi
            printf '\211\120\116\107\015\012\032\012\000\000\000\015\111\110\104\122\000\000\000\001\000\000\000\001\010\000\000\000\000\072\176\233\125\000\000\000\012\111\104\101\124\170\332\143\140\000\000\000\002\000\001\345\047\336\374\000\000\000\000\111\105\116\104\256\102\140\202' > page-000001.png"#;
        let job = SaneJob {
            args: vec!["--source=ADF".into()],
            glass: Some((vec!["--source=Flatbed".into()], Deskew::StillOn, Hardware::default())),
            feeder: true,
            source: Source::Auto,
            deskew: Deskew::Unavailable,
            dpi: 300,
            hardware: Hardware::default(),
            device: format!("sane-test-{}", line!()),
        };
        let command = || {
            let mut cmd = std::process::Command::new("/bin/sh");
            cmd.arg("-c").arg(script).arg("scanimage");
            cmd
        };
        let result = job.acquire_with_in(chosen.path(), command, || false, |_| {});
        let left: Vec<_> = fs::read_dir(chosen.path()).unwrap().map(|entry| entry.unwrap().path()).collect();
        for folder in &left {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder.join("kept"), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let scan = result.expect("the glass scan follows the empty feeder");
        assert_eq!((scan.source, scan.files.len()), (Source::Glass, 1));
        let [folder] = left.as_slice() else { panic!("the feeder's folder alone should remain, found {left:?}") };
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert!(scan.warning.as_deref().is_some_and(|warning| warning.contains(&name)), "the warning names {name}: {:?}", scan.warning);
    }

    #[test]
    fn a_page_in_its_part_file_or_cut_short_is_not_counted_until_published() {
        let folder = tempfile::tempdir().unwrap();
        let (head, end) = (&b"\x89PNG\r\n\x1a\n"[..], &b"\0\0\0\0IEND\xaeB\x60\x82"[..]);
        let events = std::sync::Mutex::new(Vec::new());
        let report = |event| events.lock().unwrap().push(event);
        let mut counted = 0;
        let mut check = |step: &str, expected: usize| {
            count_published(folder.path(), &mut counted, 10, &report);
            assert_eq!(counted, expected, "{step}");
        };
        let part = folder.path().join("page-000001.png.part");
        let page = folder.path().join("page-000001.png");
        fs::write(&part, [head, end].concat()).unwrap();
        check("a whole page still in its .part file", 0);
        fs::write(&page, head).unwrap();
        check("a page under its final name, cut short", 0);
        fs::rename(&part, &page).unwrap();
        check("the page renamed into place", 1);
        check("the same page seen again", 1);
        assert_eq!(events.into_inner().unwrap(), [ScanEvent::ImagesScanned(1)]);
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
