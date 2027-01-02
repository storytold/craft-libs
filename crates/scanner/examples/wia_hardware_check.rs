//! One-run hardware check for Windows scanners. A scanner owner runs it once, with the scanner attached, and pastes its
//! summary block into the pull request:
//!
//! ```text
//! cargo run --locked -p craft-scanner --example wia_hardware_check -- [part of the scanner's name] [git revision]
//! ```
//!
//! The revision is the full commit id under test. `CRAFT_SCANNER_REV` may name it instead; with neither, the summary says
//! "not recorded" and FAILs. The scanner is chosen by part of its name, or by number. The summary shows the scanner's model
//! and a shortened SHA-256 of its device id, never the id itself, and no full folder path. The process exits zero only
//! for PASS or PASS WITH UNCHECKED ITEMS, and nonzero for FAIL, NOT COMPLETED, or a platform where it does not run.
//!
//! It scans one page on the glass, then from the feeder with the scan cancelled after the first page completes. It prints
//! each file returned and each file kept for recovery, with its size, its SHA-256 and whether its end marker is there,
//! then checks that the device opens again. The SHA-256 is of the bytes the library returned or recovered; it is not
//! compared with anything the driver wrote on its own. An end marker shows only that a file was not cut short; it is not
//! a decode. A page count is checked only for PNG and JPEG, one image per file; other formats are NOT CHECKED. The format
//! is the driver's choice, as the public `Settings` has no format option. The run uses the `windows_scan` API and the
//! crate's public types, and the standard clock for timestamps; it adds no dependency. On other platforms it prints that it is
//! unsupported and exits.

use std::process::ExitCode;

#[cfg(not(windows))]
fn main() -> ExitCode {
    println!("unsupported: wia_hardware_check runs only on Windows, where Windows.Devices.Scanners is available.");
    // No result is made here, so this is not a pass.
    ExitCode::FAILURE
}

#[cfg(windows)]
fn main() -> ExitCode {
    check::run()
}

#[cfg(windows)]
mod check {
    use craft_scanner::windows_scan::{self, WindowsScan, WindowsScanner};
    use craft_scanner::{Capabilities, ScanError, ScanEvent, Settings, Source, StopOutcome};
    use std::io::{self, BufRead, Read, Write};
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, PoisonError};
    use std::time::{Duration, Instant};

    /// Prints a line with every secret replaced. All output of the check goes through it, so no line can show a device id
    /// or a folder path, including a warning or an error from the driver.
    macro_rules! say {
        ($($arg:tt)*) => {
            println!("{}", redact_now(&format!($($arg)*)))
        };
    }

    /// Text that output must not show, each with its stand-in: the raw device id and the folders, whose paths name the
    /// user. Each is hidden as soon as it is known, so output from before a device is opened is covered too.
    static SECRETS: Mutex<Vec<(String, &'static str)>> = Mutex::new(Vec::new());

    fn hide(secret: &str, stand_in: &'static str) {
        if !secret.is_empty() {
            SECRETS.lock().unwrap_or_else(PoisonError::into_inner).push((secret.to_owned(), stand_in));
        }
    }

    /// `text` with every hidden secret replaced. The longest secrets go first, so a folder inside the temporary folder
    /// is replaced as the folder, not as its parent.
    fn redact_now(text: &str) -> String {
        let secrets = SECRETS.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ordered: Vec<&(String, &'static str)> = secrets.iter().collect();
        ordered.sort_by_key(|(secret, _)| std::cmp::Reverse(secret.len()));
        ordered.into_iter().fold(text.to_owned(), |text, (secret, stand_in)| text.replace(secret.as_str(), stand_in))
    }

    /// Ordered from best to worst, so the worst of several verdicts is their maximum.
    #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    enum Verdict {
        Pass,
        NotChecked,
        Fail,
    }

    impl Verdict {
        fn word(self) -> &'static str {
            match self {
                Self::Pass => "PASS",
                Self::Fail => "FAIL",
                Self::NotChecked => "NOT CHECKED",
            }
        }
    }

    /// One line of the summary block, and the lines printed under it.
    struct Check {
        name: &'static str,
        verdict: Verdict,
        detail: String,
        /// One line per file: its name, size, SHA-256, format and end marker.
        files: Vec<String>,
    }

    impl Check {
        fn new(name: &'static str, verdict: Verdict, detail: impl Into<String>) -> Self {
            Self { name, verdict, detail: detail.into(), files: Vec::new() }
        }
    }

    struct Summary {
        started: String,
        revision: String,
        platform: String,
        device: String,
        settings: Vec<String>,
        /// The driver's completed-file counts and the cancel point, one line per scan.
        counts: Vec<String>,
        checks: Vec<Check>,
        /// Why the run stopped before its last check, when it did.
        incomplete: Option<String>,
    }

    impl Summary {
        fn new(started: String, revision: String, platform: String) -> Self {
            Self {
                started,
                revision,
                platform,
                device: "not opened".into(),
                settings: Vec::new(),
                counts: Vec::new(),
                checks: Vec::new(),
                incomplete: None,
            }
        }
    }

    /// Whether a scan's folders were released by their jobs once the wait ended. Anything but `Ready` means the device
    /// and the folder cannot yet be trusted, so no recovery file is read and the device is not reopened.
    #[derive(Clone, PartialEq, Eq)]
    enum Settled {
        /// No scan folder is in use.
        Ready,
        /// Folders still in use when the wait's limit was reached.
        Pending { busy: usize, seconds: u64 },
        /// The folders could not be listed, so their release is unknown.
        Unknown(String),
    }

    impl Settled {
        /// Why a line that needs the folders released is NOT CHECKED, or `None` when they were released.
        fn blocked(&self) -> Option<String> {
            match self {
                Self::Ready => None,
                Self::Pending { busy, seconds } => {
                    Some(format!("{busy} scan folder(s) still in use after {seconds} s, so the driver has not released them"))
                }
                Self::Unknown(message) => Some(format!("the scan folders could not be listed: {message}")),
            }
        }
    }

    /// One scan: what Windows returned, the completed-file count the driver reported at the cancel (`None` when no cancel
    /// was sent), and the completed-file count the driver reported in all.
    struct Run {
        result: Result<WindowsScan, ScanError>,
        cancel_at: Option<u32>,
        completed: u32,
    }

    /// What one source's scan adds to the receipt: its checks, its folder's state after the wait, and its counts line.
    struct Scanned {
        checks: Vec<Check>,
        settled: Settled,
        count: String,
    }

    const GLASS_PAGE: &str = "glass: page returned";
    const FEEDER_FIRST_PAGE: &str = "feeder: first page returned after the cancel";
    const FEEDER_CANCEL: &str = "feeder: cancel confirmed by driver";
    const FEEDER_RETURNED: &str = "feeder: returned pages";
    const REOPEN: &str = "device opens again after the scans";
    /// How long to wait for a cancelled scan's folder to be released: the completion watcher's own limit.
    const SETTLE_LIMIT: Duration = Duration::from_secs(600);
    /// How often the wait reports that it is still going.
    const PROGRESS_EVERY: Duration = Duration::from_secs(15);

    /// Files are hashed in chunks of this size, so a file is never read whole into memory.
    const CHUNK: usize = 64 * 1024;
    /// The first bytes that name a file's format, and the last bytes in which its end marker is looked for.
    const HEAD: usize = 8;
    const TAIL: usize = 1024;

    /// A file's size, SHA-256, and what its first and last bytes show.
    struct Digest {
        name: String,
        len: u64,
        sha256: String,
        format: &'static str,
        /// `Some(true)` when the format's end marker is there, `Some(false)` when it is not, `None` when the format's
        /// end marker is not read here.
        end_marker: Option<bool>,
    }

    /// Accumulates a file's digest from its chunks.
    struct Hashing {
        sha: Sha256,
        len: u64,
        head: Vec<u8>,
        tail: Vec<u8>,
    }

    impl Hashing {
        fn new() -> Self {
            Self { sha: Sha256::new(), len: 0, head: Vec::with_capacity(HEAD), tail: Vec::with_capacity(TAIL + CHUNK) }
        }

        fn feed(&mut self, chunk: &[u8]) {
            self.sha.update(chunk);
            self.len += chunk.len() as u64;
            let room = HEAD - self.head.len();
            self.head.extend_from_slice(&chunk[..room.min(chunk.len())]);
            self.tail.extend_from_slice(chunk);
            if self.tail.len() > TAIL {
                let excess = self.tail.len() - TAIL;
                self.tail.drain(..excess);
            }
        }

        fn finish(self, name: String) -> Digest {
            let (format, end_marker) = classify(&self.head, &self.tail);
            Digest { name, len: self.len, sha256: self.sha.finish(), format, end_marker }
        }
    }

    pub fn run() -> ExitCode {
        // The temporary folder is the parent of every scan folder, so it is hidden before anything can print a path.
        hide(&std::env::temp_dir().display().to_string(), "<temp folder>");
        let started = now();
        say!("Started (UTC): {started}");
        let revision = revision();
        say!("Revision: {revision}");
        let platform = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
        let mut summary = Summary::new(started, revision, platform);
        summary.checks.push(revision_check(&summary.revision));
        let self_check = digest_self_check();
        let proceed = self_check.verdict != Verdict::Fail;
        summary.checks.push(self_check);
        if proceed && let Err(message) = session(&mut summary) {
            summary.incomplete = Some(message);
        }
        print_summary(&summary)
    }

    fn now() -> String {
        format!("unix-seconds {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()))
    }

    /// The git revision named by the second argument, else `CRAFT_SCANNER_REV`, else "not recorded".
    fn revision() -> String {
        std::env::args()
            .nth(2)
            .or_else(|| std::env::var("CRAFT_SCANNER_REV").ok())
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| "not recorded".to_owned())
    }

    /// The device's shortened SHA-256: enough to tell devices apart in a receipt, without the id itself.
    fn short_id(id: &str) -> String {
        sha256_hex(id.as_bytes()).chars().take(12).collect()
    }

    fn describe_settings(settings: &Settings) -> String {
        format!("{:?}: {} dpi, {:?} colour, {:?} paper", settings.source, settings.dpi, settings.colour, settings.paper)
    }

    fn session(summary: &mut Summary) -> Result<(), String> {
        let devices = windows_scan::installed().map_err(|e| format!("could not list the installed scanners: {e}"))?;
        if devices.is_empty() {
            return Err("Windows lists no installed scanner.".into());
        }
        let (id, name) = choose(&devices, std::env::args().nth(1))?;
        // Hidden before the scanner is opened, so an error from opening it cannot show the id.
        hide(&id, "<device id>");
        let (scanner, caps) = WindowsScanner::open(&id, &name).map_err(|e| format!("could not open the scanner: {e}"))?;
        summary.device = format!("{} (device id sha256 {})", caps.model, short_id(&id));
        say!("Device: {}", summary.device);
        say!("Sources: {:?}", caps.sources());
        let root = scratch_folder()?;
        hide(&root.display().to_string(), "<scratch folder>");
        say!("Scan files are kept in {} under the system temporary folder; the full path is not printed.", display_name(&root));
        for source in [Source::Glass, Source::Feeder] {
            if caps.sources().contains(&source) {
                summary.settings.push(match settings_for(&caps, source) {
                    Ok(settings) => describe_settings(&settings),
                    Err(message) => format!("{source:?}: {message}"),
                });
            }
        }
        summary.settings.push("format: chosen by the driver, as the public Settings has no format option; each file names its format".into());
        // The device is reopened only when every scan it ran has released its folder; the first scan that did not says why.
        let mut settle = Settled::Ready;
        if caps.sources().contains(&Source::Glass) {
            let scanned = glass(&scanner, &caps, &root)?;
            summary.checks.extend(scanned.checks);
            summary.counts.push(scanned.count);
            if settle == Settled::Ready {
                settle = scanned.settled;
            }
        } else {
            summary.checks.push(not_run(GLASS_PAGE, "the device offers no flatbed"));
        }
        if caps.sources().contains(&Source::Feeder) {
            let scanned = feeder(&scanner, &caps, &root)?;
            summary.checks.extend(scanned.checks);
            summary.counts.push(scanned.count);
            if settle == Settled::Ready {
                settle = scanned.settled;
            }
        } else {
            summary.checks.push(not_run(FEEDER_FIRST_PAGE, "the device offers no feeder"));
        }
        summary.checks.push(match settle.blocked() {
            Some(reason) => not_run(REOPEN, &format!("not attempted: {reason}")),
            None => reopens(&id, &name),
        });
        Ok(())
    }

    fn not_run(name: &'static str, detail: &str) -> Check {
        Check::new(name, Verdict::NotChecked, detail)
    }

    /// The chosen device's (id, name): the only one whose name or id contains `filter` (ignoring case), else the one the
    /// operator picks by number. The id is not printed; its shortened SHA-256 identifies each device in the list.
    fn choose(devices: &[(String, String)], filter: Option<String>) -> Result<(String, String), String> {
        for (number, (id, name)) in devices.iter().enumerate() {
            say!("  {}. {name} (device id sha256 {})", number + 1, short_id(id));
        }
        let needle = filter.map(|text| text.to_lowercase());
        let matching: Vec<usize> = devices
            .iter()
            .enumerate()
            .filter(|(_, (id, name))| needle.as_deref().is_none_or(|n| name.to_lowercase().contains(n) || id.to_lowercase().contains(n)))
            .map(|(index, _)| index)
            .collect();
        let index = match matching.as_slice() {
            [only] => *only,
            _ => read_number(devices.len())?,
        };
        devices.get(index).cloned().ok_or_else(|| "that scanner number is not in the list".to_owned())
    }

    fn read_number(count: usize) -> Result<usize, String> {
        loop {
            let answer = ask(&format!("Choose a scanner by number (1-{count}): "))?;
            match answer.parse::<usize>() {
                Ok(number) if (1..=count).contains(&number) => return Ok(number - 1),
                _ => say!("Enter a number from 1 to {count}."),
            }
        }
    }

    fn ask(prompt: &str) -> Result<String, String> {
        print!("{prompt}");
        io::stdout().flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("the input ended".into());
        }
        Ok(line.trim().to_owned())
    }

    /// Show what the operator must do, and wait for them to start (or stop with `q`).
    fn pause(instruction: &str) -> Result<(), String> {
        say!("{instruction}");
        if ask("Press Enter to start, or type q to stop: ")?.eq_ignore_ascii_case("q") {
            return Err("stopped by the operator".into());
        }
        Ok(())
    }

    fn scratch_folder() -> Result<PathBuf, String> {
        let root = std::env::temp_dir()
            .join(format!("craft-wia-check-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())));
        std::fs::create_dir_all(&root).map_err(|e| format!("could not create the scan folder: {e}"))?;
        Ok(root)
    }

    fn make_folder(root: &Path, label: &str) -> Result<PathBuf, String> {
        let folder = root.join(label);
        std::fs::create_dir_all(&folder).map_err(|e| format!("could not create the {label} folder: {e}"))?;
        Ok(folder)
    }

    /// The driver's first colour mode, resolution (300 dpi when offered) and paper size for `source`.
    fn settings_for(caps: &Capabilities, source: Source) -> Result<Settings, String> {
        let colour = caps.colours(source).first().copied().ok_or("the driver offers no colour mode for this source")?;
        let resolutions = caps.resolutions(source, colour);
        let dpi = if resolutions.contains(&300) { 300 } else { *resolutions.first().ok_or("the driver offers no resolution for this source")? };
        let paper = *caps.papers(source, colour, dpi).first().ok_or("the driver offers no paper size at that resolution")?;
        Ok(Settings::new(source, dpi, colour, paper))
    }

    /// One scan. With `cancel_after_first`, the scan is cancelled as soon as the driver reports its first completed file.
    fn scan_once(scanner: &WindowsScanner, settings: Settings, folder: &Path, cancel_after_first: bool) -> Result<Run, String> {
        let job = scanner.prepare(settings).map_err(|e| format!("could not prepare the scan: {e}"))?;
        let cancel = AtomicBool::new(false);
        let cancel_point = AtomicU32::new(0);
        let completed = AtomicU32::new(0);
        let result = job.acquire_in(
            folder,
            || cancel.load(Ordering::SeqCst),
            |event| {
                if let ScanEvent::WindowsTransfer { files, .. } = event {
                    completed.fetch_max(files, Ordering::SeqCst);
                    if cancel_after_first && files >= 1 && !cancel.load(Ordering::SeqCst) {
                        cancel.store(true, Ordering::SeqCst);
                        cancel_point.store(files, Ordering::SeqCst);
                        say!("  {} a page completed ({files} so far): cancelling after it", now());
                    }
                }
            },
        );
        let cancel_at = cancel.load(Ordering::SeqCst).then(|| cancel_point.load(Ordering::SeqCst));
        Ok(Run { result, cancel_at, completed: completed.load(Ordering::SeqCst) })
    }

    /// A source that could not be scanned at all: its line is a FAIL, and the run goes on to the rest.
    fn unscanned(name: &'static str, message: String) -> Check {
        Check::new(name, Verdict::Fail, message)
    }

    fn glass(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Scanned, String> {
        pause("Place one page face down on the glass.")?;
        Ok(glass_scan(scanner, caps, root).unwrap_or_else(|message| Scanned {
            checks: vec![unscanned(GLASS_PAGE, message)],
            settled: Settled::Ready,
            count: "glass: no scan was made".into(),
        }))
    }

    /// One glass scan and its folder's state. An error before the job starts leaves no job to wait for, so it is `Ready`.
    fn glass_scan(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Scanned, String> {
        let settings = settings_for(caps, Source::Glass)?;
        let folder = make_folder(root, "glass")?;
        say!("{} glass scan: {}", now(), describe_settings(&settings));
        let run = scan_once(scanner, settings, &folder, false)?;
        say!("  completed files reported by the driver: {}", run.completed);
        let settled = wait_for_scan_folders(&folder);
        let check = match &run.result {
            Ok(scan) => {
                print_warning(scan.warning.as_deref());
                say!("  returned {} file(s); stop: {:?}", scan.files.len(), scan.stop);
                glass_check(&digests_of(&scan.files), run.completed)
            }
            Err(error) => Check::new(GLASS_PAGE, Verdict::Fail, error.to_string()),
        };
        say!("{} glass scan ended", now());
        let count = format!("glass: driver reported {} completed file(s)", run.completed);
        Ok(Scanned { checks: vec![check], settled, count })
    }

    fn feeder(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Scanned, String> {
        pause("Load at least three pages face up in the feeder. The scan is cancelled after the first page completes.")?;
        Ok(feeder_scan(scanner, caps, root).unwrap_or_else(|message| Scanned {
            checks: vec![unscanned(FEEDER_FIRST_PAGE, message)],
            settled: Settled::Ready,
            count: "feeder: no scan was made".into(),
        }))
    }

    /// One feeder scan with its cancel, and the state of its folder after the wait. An error before the job starts leaves
    /// no job to wait for, so it is `Ready`.
    fn feeder_scan(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Scanned, String> {
        let settings = settings_for(caps, Source::Feeder)?;
        let folder = make_folder(root, "feeder")?;
        say!("{} feeder scan: {}", now(), describe_settings(&settings));
        let run = scan_once(scanner, settings, &folder, true)?;
        say!("{} feeder scan ended; completed files reported by the driver: {}", now(), run.completed);
        let settled = wait_for_scan_folders(&folder);
        let mut checks = vec![first_page(&run), cancel_check(&run)];
        let returned = match &run.result {
            Ok(scan) => {
                print_warning(scan.warning.as_deref());
                say!("  returned {} file(s); stop: {:?}", scan.files.len(), scan.stop);
                digests_of(&scan.files)
            }
            Err(_) => Vec::new(),
        };
        checks.push(judged(FEEDER_RETURNED, &returned, "returned"));
        let (kept_result, kept) = kept_check(&folder, &settled);
        checks.push(kept_result);
        checks.push(incomplete_check(&returned, kept.as_deref()));
        checks.push(accounted_check(&returned, kept.as_deref(), run.completed));
        checks.push(folders_free(&folder, &settled));
        let cancel = match run.cancel_at {
            Some(files) => format!("sent after {files} completed"),
            None => "not sent".to_owned(),
        };
        let count = format!("feeder: driver reported {} completed file(s); cancel {cancel}", run.completed);
        Ok(Scanned { checks, settled, count })
    }

    /// Wait, for up to `SETTLE_LIMIT`, while a `craft-scan-` folder under `folder` is still in use: a job whose stop is
    /// unconfirmed keeps its folder until its watcher lets go. Reports the wait every `PROGRESS_EVERY`. Returns `Ready`
    /// once none is in use, `Pending` when the limit is reached first, and `Unknown` when the folder cannot be listed.
    fn wait_for_scan_folders(folder: &Path) -> Settled {
        let started = Instant::now();
        let mut next_report = PROGRESS_EVERY;
        loop {
            let scans = match named_in(folder, "craft-scan-") {
                Ok(scans) => scans,
                Err(message) => return Settled::Unknown(message),
            };
            let busy = scans.iter().filter(|scan| windows_scan::scan_folder_in_use(scan)).count();
            let elapsed = started.elapsed();
            if busy == 0 {
                return Settled::Ready;
            }
            if elapsed >= SETTLE_LIMIT {
                return Settled::Pending { busy, seconds: elapsed.as_secs() };
            }
            if elapsed >= next_report {
                say!("{} still waiting: {busy} scan folder(s) in use after {} s", now(), elapsed.as_secs());
                next_report += PROGRESS_EVERY;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Whether the first page came back once the cancel was sent. How the driver confirmed the stop is a separate line,
    /// see [`cancel_check`], so a slow confirmation does not fail a page that was returned.
    fn first_page(run: &Run) -> Check {
        let (verdict, detail) = match &run.result {
            Err(error) => (Verdict::Fail, error.to_string()),
            Ok(scan) if run.cancel_at.is_none() => {
                (Verdict::Fail, format!("no page completed, so the cancel was never sent; {} page(s) returned", scan.files.len()))
            }
            Ok(scan) if scan.files.is_empty() => (Verdict::Fail, "no page was returned".to_owned()),
            Ok(scan) => (Verdict::Pass, format!("{} page(s) returned after the cancel was sent", scan.files.len())),
        };
        Check::new(FEEDER_FIRST_PAGE, verdict, detail)
    }

    /// How the driver confirmed the cancel. PASS only when it confirmed it. Any other outcome, including a slow
    /// confirmation (`Unconfirmed`), is NOT CHECKED with the outcome named: the library handles it by keeping the job's
    /// folder until its watcher releases it, so it is not a failure of the device.
    fn cancel_check(run: &Run) -> Check {
        let (verdict, detail) = match &run.result {
            Err(_) => (Verdict::NotChecked, "the scan returned an error, so no stop outcome was reported".to_owned()),
            Ok(_) if run.cancel_at.is_none() => (Verdict::NotChecked, "no cancel was sent, as no page completed".to_owned()),
            Ok(scan) => match scan.stop {
                Some(StopOutcome::Cancelled) => (Verdict::Pass, "the driver confirmed the cancel".to_owned()),
                Some(StopOutcome::Unconfirmed) => (Verdict::NotChecked, "the stop is Unconfirmed: the driver did not confirm in time".to_owned()),
                Some(outcome) => (Verdict::NotChecked, format!("the stop is {outcome:?}, not a confirmed cancel, so the cancel is NOT CHECKED")),
                None => (Verdict::NotChecked, "no stop outcome was reported, so the cancel is NOT CHECKED".to_owned()),
            },
        };
        Check::new(FEEDER_CANCEL, verdict, detail)
    }

    /// The files kept for recovery under `folder`, or `None` when they were not read: the folders were not released, so
    /// nothing under them is read. Without a `craft-recovery-` folder nothing was kept to check; an unreadable folder
    /// fails, as pages kept there may be unseen.
    fn kept_check(folder: &Path, settled: &Settled) -> (Check, Option<Vec<Digest>>) {
        const NAME: &str = "feeder: kept for recovery";
        if let Some(reason) = settled.blocked() {
            return (Check::new(NAME, Verdict::NotChecked, format!("not read: {reason}")), None);
        }
        let folders = match named_in(folder, "craft-recovery-") {
            Ok(folders) => folders,
            Err(message) => {
                let detail = format!("could not list the recovery folders, so kept pages are not checked: {message}");
                return (Check::new(NAME, Verdict::Fail, detail), None);
            }
        };
        if folders.is_empty() {
            let detail = "no recovery folder was made, so nothing was kept to check";
            return (Check::new(NAME, Verdict::NotChecked, detail), Some(Vec::new()));
        }
        match read_kept(&folders) {
            Err(message) => {
                let detail = format!("could not read the recovery folder, so kept pages are not checked: {message}");
                (Check::new(NAME, Verdict::Fail, detail), None)
            }
            Ok(kept) if kept.is_empty() => {
                let detail = "a recovery folder was made but holds no file, so nothing kept was checked";
                (Check::new(NAME, Verdict::NotChecked, detail), Some(kept))
            }
            Ok(kept) => (judged(NAME, &kept, "kept for recovery"), Some(kept)),
        }
    }

    /// Whether an incomplete file was seen among those returned or kept. That is evidence an incomplete page occurred;
    /// its absence is not evidence that none did, so the check is NOT CHECKED unless it is found. `kept` is `None` when
    /// the recovery files were not read, and then they are named as unchecked.
    fn incomplete_check(returned: &[Digest], kept: Option<&[Digest]>) -> Check {
        const NAME: &str = "feeder: incomplete page from the cancel";
        let kept_files: &[Digest] = kept.unwrap_or(&[]);
        let seen: Vec<&str> =
            returned.iter().chain(kept_files).filter(|digest| digest.end_marker == Some(false)).map(|digest| digest.name.as_str()).collect();
        if !seen.is_empty() {
            return Check::new(NAME, Verdict::Fail, format!("incomplete file(s) among those returned or kept: {}", seen.join(", ")));
        }
        let read = match kept {
            Some(kept) => format!("{} returned or kept file(s)", returned.len() + kept.len()),
            None => format!("{} returned file(s); the kept files were not read", returned.len()),
        };
        let detail = format!("none among the {read}; whether the cancel left an incomplete page that was neither returned nor kept is not checked");
        Check::new(NAME, Verdict::NotChecked, detail)
    }

    /// Whether every scan folder under `root` has been released by its job. A listing that finds none, or cannot be read,
    /// is not a release. Unless the wait found the folders released, the check is NOT CHECKED with the wait's reason.
    fn folders_free(root: &Path, settled: &Settled) -> Check {
        const NAME: &str = "feeder: scan folder released after the job ended";
        if let Some(reason) = settled.blocked() {
            return Check::new(NAME, Verdict::NotChecked, format!("not checked: {reason}"));
        }
        let folders = match named_in(root, "craft-scan-") {
            Ok(folders) => folders,
            Err(message) => {
                let detail = format!("could not list the scan folders, so the release is not checked: {message}");
                return Check::new(NAME, Verdict::NotChecked, detail);
            }
        };
        if folders.is_empty() {
            return Check::new(NAME, Verdict::NotChecked, "no scan folder was found, so the release is not checked");
        }
        let busy: Vec<String> = folders.iter().filter(|folder| windows_scan::scan_folder_in_use(folder)).map(|folder| display_name(folder)).collect();
        if busy.is_empty() {
            Check::new(NAME, Verdict::Pass, format!("{} scan folder(s), none in use", folders.len()))
        } else {
            Check::new(NAME, Verdict::Fail, format!("still in use: {}", busy.join(", ")))
        }
    }

    /// Whether the device opens again after the scans. Called only once the scans' folders are released.
    fn reopens(id: &str, name: &str) -> Check {
        let started = Instant::now();
        match WindowsScanner::open(id, name) {
            Ok(_) => Check::new(REOPEN, Verdict::Pass, format!("the device opens again after {:.1} seconds", started.elapsed().as_secs_f64())),
            Err(error) => Check::new(REOPEN, Verdict::Fail, format!("the device did not open again: {error}")),
        }
    }

    fn print_warning(warning: Option<&str>) {
        if let Some(text) = warning {
            say!("  warning: {text}");
        }
    }

    /// Digests of files the library returned, whose bytes are already in memory.
    fn digests_of(files: &[(String, Vec<u8>)]) -> Vec<Digest> {
        files
            .iter()
            .map(|(name, bytes)| {
                let mut hashing = Hashing::new();
                for chunk in bytes.chunks(CHUNK) {
                    hashing.feed(chunk);
                }
                hashing.finish(name.clone())
            })
            .collect()
    }

    /// Digest a file on disk, reading it in chunks of `CHUNK` bytes.
    fn digest_file(path: &Path) -> Result<Digest, String> {
        let name = display_name(path);
        let mut file = std::fs::File::open(path).map_err(|e| format!("could not open {name}: {e}"))?;
        let mut hashing = Hashing::new();
        let mut buffer = vec![0u8; CHUNK];
        loop {
            match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => hashing.feed(&buffer[..read]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(format!("could not read {name}: {error}")),
            }
        }
        Ok(hashing.finish(name))
    }

    /// The format a file's first bytes name, and whether its end marker is in its last bytes. Only PNG, JPEG and PDF
    /// have an end marker read here; TIFF and anything else is named, if at all, with no end marker checked.
    fn classify(head: &[u8], tail: &[u8]) -> (&'static str, Option<bool>) {
        if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("PNG", Some(tail.ends_with(b"IEND\xaeB`\x82")))
        } else if head.starts_with(&[0xff, 0xd8]) {
            ("JPEG", Some(tail.ends_with(&[0xff, 0xd9])))
        } else if head.starts_with(b"%PDF") {
            ("PDF", Some(tail.windows(5).any(|window| window == b"%%EOF")))
        } else if head.starts_with(b"II*\0") || head.starts_with(b"MM\0*") {
            ("TIFF", None)
        } else {
            ("unidentified", None)
        }
    }

    /// A file alone: an incomplete one fails; a PNG or JPEG with its end marker passes, one image per file; any other
    /// format is not checked for its page count, so it is not a pass.
    fn file_verdict(digest: &Digest) -> Verdict {
        match (digest.format, digest.end_marker) {
            (_, Some(false)) => Verdict::Fail,
            ("PNG" | "JPEG", Some(true)) => Verdict::Pass,
            _ => Verdict::NotChecked,
        }
    }

    fn file_line(digest: &Digest) -> String {
        let marker = match digest.end_marker {
            Some(true) => "end marker present",
            Some(false) => "END MARKER MISSING (incomplete)",
            None => "end marker not checked",
        };
        let pages = if matches!(digest.format, "PNG" | "JPEG") { "" } else { ", page count NOT CHECKED" };
        format!("{}  {} bytes  sha256 {}  {}  {marker}{pages}", digest.name, digest.len, digest.sha256, digest.format)
    }

    /// The verdict on a set of files, printed with one line per file. End markers show only that a file was not cut short.
    fn judged(name: &'static str, digests: &[Digest], what: &str) -> Check {
        if digests.is_empty() {
            return Check::new(name, Verdict::Fail, format!("no file was {what}"));
        }
        let verdict = digests.iter().map(file_verdict).fold(Verdict::Pass, Verdict::max);
        let files: Vec<String> = digests.iter().map(file_line).collect();
        for line in &files {
            say!("  {line}");
        }
        let mut unchecked: Vec<&str> = digests.iter().filter(|digest| !matches!(digest.format, "PNG" | "JPEG")).map(|digest| digest.format).collect();
        unchecked.sort_unstable();
        unchecked.dedup();
        let mut detail = format!("{} file(s) {what}; end markers show only that a file was not cut short, not that it decodes", digests.len());
        if !unchecked.is_empty() {
            detail.push_str(&format!("; page count NOT CHECKED for {}, which can hold several pages", unchecked.join(", ")));
        }
        Check { name, verdict, detail, files }
    }

    /// `check` with `other` applied as well: the worse verdict, and both details.
    fn also(mut check: Check, other: Check) -> Check {
        check.verdict = check.verdict.max(other.verdict);
        check.detail = format!("{}; {}", check.detail, other.detail);
        check
    }

    /// The files a run evidences against the driver's completed count. Each file's page count is checked only for PNG and
    /// JPEG, which hold one page each; any other format makes the count NOT CHECKED, as it can hold several pages.
    fn count_check(name: &'static str, evidenced: &[&Digest], completed: u32) -> Check {
        let pages_checked = evidenced.iter().all(|digest| matches!(digest.format, "PNG" | "JPEG"));
        let (verdict, detail) = if !pages_checked {
            (Verdict::NotChecked, "page count NOT CHECKED, as a file of this format can hold several pages".to_owned())
        } else if completed == 0 {
            (Verdict::NotChecked, "the driver reported no completed file, so the count is not checked".to_owned())
        } else if evidenced.len() == completed as usize {
            (Verdict::Pass, format!("{} page(s) evidenced, as the driver completed {completed}", evidenced.len()))
        } else {
            (Verdict::Fail, format!("{} page(s) evidenced, but the driver completed {completed}", evidenced.len()))
        };
        Check::new(name, verdict, detail)
    }

    /// The glass line: its file is judged alone, the driver's completed count is compared with the file, and a PNG or
    /// JPEG glass scan must return exactly one page.
    fn glass_check(digests: &[Digest], completed: u32) -> Check {
        let evidenced: Vec<&Digest> = digests.iter().collect();
        let mut check = also(judged(GLASS_PAGE, digests, "returned"), count_check(GLASS_PAGE, &evidenced, completed));
        let pages_checked = digests.iter().all(|digest| matches!(digest.format, "PNG" | "JPEG"));
        if pages_checked && digests.len() > 1 {
            let detail = format!("the glass scan must return exactly one page, but returned {}", digests.len());
            check = also(check, Check::new(GLASS_PAGE, Verdict::Fail, detail));
        }
        check
    }

    /// The pages a feeder run evidences, returned and kept, against the driver's completed count. A page still unread is
    /// not among the returned pages, so the two sets do not overlap. Unread kept files make the count NOT CHECKED.
    fn accounted_check(returned: &[Digest], kept: Option<&[Digest]>, completed: u32) -> Check {
        const NAME: &str = "feeder: returned and kept pages against the driver's completed count";
        let Some(kept) = kept else {
            return Check::new(NAME, Verdict::NotChecked, "the kept files were not read, so the count is not checked");
        };
        let evidenced: Vec<&Digest> = returned.iter().chain(kept).collect();
        count_check(NAME, &evidenced, completed)
    }

    /// The receipt is for one exact commit, so the revision must be a full commit id. Without one, the receipt cannot pass.
    fn revision_check(revision: &str) -> Check {
        const NAME: &str = "revision recorded";
        let full = matches!(revision.len(), 40 | 64) && revision.bytes().all(|byte| byte.is_ascii_hexdigit());
        if full {
            Check::new(NAME, Verdict::Pass, format!("commit {revision}"))
        } else {
            let detail = "no full commit id was given, so this receipt cannot pass: pass the output of `git rev-parse HEAD` \
                          as the second argument, or set CRAFT_SCANNER_REV";
            Check::new(NAME, Verdict::Fail, detail)
        }
    }

    /// The folders directly under `root` whose names start with `prefix`. An unreadable `root` is an error, not an empty list.
    fn named_in(root: &Path, prefix: &str) -> Result<Vec<PathBuf>, String> {
        let entries = std::fs::read_dir(root).map_err(|e| format!("could not read the scan folder: {e}"))?;
        let mut folders = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("could not read a folder entry: {e}"))?;
            let is_dir = entry.file_type().map_err(|e| format!("could not read a folder entry: {e}"))?.is_dir();
            if is_dir && display_name(&entry.path()).starts_with(prefix) {
                folders.push(entry.path());
            }
        }
        folders.sort();
        Ok(folders)
    }

    /// The files directly in `folder`, in name order. Any entry that cannot be read is an error.
    fn files_in(folder: &Path) -> Result<Vec<PathBuf>, String> {
        let entries = std::fs::read_dir(folder).map_err(|e| format!("could not read a recovery folder: {e}"))?;
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("could not read a recovery entry: {e}"))?;
            if entry.file_type().map_err(|e| format!("could not read a recovery entry: {e}"))?.is_file() {
                files.push(entry.path());
            }
        }
        files.sort();
        Ok(files)
    }

    /// Every file kept for recovery under the given `craft-recovery-` folders, digested from disk.
    fn read_kept(folders: &[PathBuf]) -> Result<Vec<Digest>, String> {
        let mut kept = Vec::new();
        for folder in folders {
            for path in files_in(folder)? {
                kept.push(digest_file(&path)?);
            }
        }
        Ok(kept)
    }

    fn display_name(path: &Path) -> String {
        path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn overall(checks: &[Check]) -> &'static str {
        if checks.iter().any(|check| check.verdict == Verdict::Fail) {
            "FAIL"
        } else if checks.iter().any(|check| check.verdict == Verdict::NotChecked) {
            "PASS WITH UNCHECKED ITEMS"
        } else {
            "PASS"
        }
    }

    /// Prints the summary and returns the process's exit status: success only for PASS or PASS WITH UNCHECKED ITEMS.
    fn print_summary(summary: &Summary) -> ExitCode {
        println!();
        say!("=== WIA hardware check (paste into the PR) ===");
        say!("Started (UTC):  {}", summary.started);
        say!("Finished (UTC): {}", now());
        say!("Revision:       {}", summary.revision);
        say!("Platform:       {}", summary.platform);
        say!("Scanner:        {}", summary.device);
        for line in &summary.settings {
            say!("Settings:       {line}");
        }
        for line in &summary.counts {
            say!("Counts:         {line}");
        }
        for check in &summary.checks {
            say!("{:<12}{}: {}", check.verdict.word(), check.name, check.detail);
            for line in &check.files {
                say!("             {line}");
            }
        }
        let result = match &summary.incomplete {
            Some(message) => {
                say!("RESULT: NOT COMPLETED: {message}");
                "NOT COMPLETED"
            }
            None => {
                let result = overall(&summary.checks);
                say!("RESULT: {result}");
                if result == "PASS WITH UNCHECKED ITEMS" {
                    say!("        Not a failure: each NOT CHECKED line is a check this run does not make, and its reason is given above.");
                }
                result
            }
        };
        say!("=== end ===");
        if matches!(result, "PASS" | "PASS WITH UNCHECKED ITEMS") { ExitCode::SUCCESS } else { ExitCode::FAILURE }
    }

    /// Known SHA-256 values: the empty input; "abc" fed in two pieces, so the streaming path is checked; and the 56-byte
    /// NIST message, whose padding needs a second final block. A mismatch means every digest here is wrong, so no scan is made.
    fn digest_self_check() -> Check {
        const NAME: &str = "SHA-256 self-check (empty input, \"abc\" in two pieces, 56-byte NIST message)";
        const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        const NIST_56: &str = "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";
        let mut abc = Sha256::new();
        abc.update(b"a");
        abc.update(b"bc");
        let nist = sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
        if sha256_hex(b"") == EMPTY && abc.finish() == ABC && nist == NIST_56 {
            Check::new(NAME, Verdict::Pass, "matches the published values")
        } else {
            Check::new(NAME, Verdict::Fail, "does not match the published values, so the digests are not trusted and no scan was made")
        }
    }

    /// The SHA-256 of `data` as lowercase hex.
    fn sha256_hex(data: &[u8]) -> String {
        let mut sha = Sha256::new();
        sha.update(data);
        sha.finish()
    }

    /// SHA-256 (FIPS 180-4), fed in pieces so a file is hashed in chunks of any size.
    struct Sha256 {
        state: [u32; 8],
        block: [u8; 64],
        filled: usize,
        length: u64,
    }

    impl Sha256 {
        fn new() -> Self {
            Self { state: H0, block: [0; 64], filled: 0, length: 0 }
        }

        fn update(&mut self, mut data: &[u8]) {
            self.length = self.length.wrapping_add(data.len() as u64);
            if self.filled > 0 {
                let take = (64 - self.filled).min(data.len());
                self.block[self.filled..self.filled + take].copy_from_slice(&data[..take]);
                self.filled += take;
                data = &data[take..];
                if self.filled < 64 {
                    return;
                }
                let block = self.block;
                compress(&mut self.state, &block);
                self.filled = 0;
            }
            let (blocks, rest) = data.as_chunks::<64>();
            for block in blocks {
                compress(&mut self.state, block);
            }
            self.block[..rest.len()].copy_from_slice(rest);
            self.filled = rest.len();
        }

        fn finish(mut self) -> String {
            let bits = self.length.wrapping_mul(8);
            let mut last = [0u8; 128];
            last[..self.filled].copy_from_slice(&self.block[..self.filled]);
            last[self.filled] = 0x80;
            // The padding is one final block, or two when the tail leaves no room for the 8-byte length.
            let end = if self.filled < 56 { 64 } else { 128 };
            last[end - 8..end].copy_from_slice(&bits.to_be_bytes());
            for block in last[..end].as_chunks::<64>().0 {
                compress(&mut self.state, block);
            }
            self.state.iter().map(|word| format!("{word:08x}")).collect()
        }
    }

    /// SHA-256's initial hash values: the first 32 bits of the fractional parts of the square roots of the first 8 primes.
    const H0: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];

    fn compress(h: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for (k, w) in K.iter().zip(w) {
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(*k)
                .wrapping_add(w);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22)).wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (hh, g, f, e, d, c, b, a) = (g, f, e, d.wrapping_add(t1), c, b, a, t1.wrapping_add(t2));
        }
        for (h, v) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *h = h.wrapping_add(v);
        }
    }

    /// SHA-256 round constants: the first 32 bits of the fractional parts of the cube roots of the first 64 primes.
    #[rustfmt::skip]
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
        0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
        0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
        0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
}
