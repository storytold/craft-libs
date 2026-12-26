//! One-run hardware check for Windows scanners. A scanner owner runs it once, with the scanner attached, and pastes its
//! final summary block into the pull request:
//!
//! ```text
//! cargo run -p craft-scanner --example wia_hardware_check -- [part of the scanner's name or id]
//! ```
//!
//! It scans one page on the glass, then from the feeder with the scan cancelled after the first page completes. It prints
//! each page returned and each page kept for recovery, with its SHA-256 and whether its file ends as a whole image or
//! document, then checks the device opens again. It uses the `windows_scan` API and the crate's public types, and `chrono`
//! for timestamps, which the crate already depends on; it adds no dependency. On other platforms it prints that it is
//! unsupported and exits.

#[cfg(not(windows))]
fn main() {
    println!("unsupported: wia_hardware_check runs only on Windows, where Windows.Devices.Scanners is available.");
}

#[cfg(windows)]
fn main() {
    check::run();
}

#[cfg(windows)]
mod check {
    use chrono::Utc;
    use craft_scanner::windows_scan::{self, WindowsScanner};
    use craft_scanner::{Capabilities, ScanError, ScanEvent, Settings, Source, StopOutcome};
    use std::io::{self, BufRead, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Verdict {
        Pass,
        Fail,
        NotChecked,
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

    /// One line of the summary block.
    struct Check {
        name: &'static str,
        verdict: Verdict,
        detail: String,
    }

    struct Summary {
        started: String,
        device: String,
        checks: Vec<Check>,
    }

    /// One scan: what Windows returned, whether a cancel was sent, and the completed-file count the driver reported.
    struct Run {
        result: Result<windows_scan::WindowsScan, ScanError>,
        cancelled: bool,
        completed: u32,
    }

    /// A file's name and its bytes.
    type Page = (String, Vec<u8>);

    const FEEDER_FIRST_PAGE: &str = "feeder: first page returned after the cancel";
    /// How long to wait for a cancelled scan's folder to be released: the completion watcher's own limit.
    const SETTLE_LIMIT: Duration = Duration::from_secs(600);
    /// How often the wait reports that it is still going.
    const PROGRESS_EVERY: Duration = Duration::from_secs(15);

    pub fn run() {
        match session() {
            Ok(summary) => print_summary(&summary),
            Err(message) => println!("RESULT: NOT COMPLETED: {message}"),
        }
    }

    fn now() -> String {
        Utc::now().to_rfc3339()
    }

    fn session() -> Result<Summary, String> {
        let started = now();
        println!("Started (UTC): {started}");
        let devices = windows_scan::installed().map_err(|e| format!("could not list the installed scanners: {e}"))?;
        if devices.is_empty() {
            return Err("Windows lists no installed scanner.".into());
        }
        let (id, name) = choose(&devices, std::env::args().nth(1))?;
        let device = format!("{name} [{id}]");
        println!("Device: {device}");
        let (scanner, caps) = WindowsScanner::open(&id, &name).map_err(|e| format!("could not open the scanner: {e}"))?;
        println!("Model: {}", caps.model);
        println!("Sources: {:?}", caps.sources());
        let root = scratch_folder()?;
        println!("Scan folders (kept for inspection): {}", root.display());
        let mut checks = Vec::new();
        if caps.sources().contains(&Source::Glass) {
            checks.push(glass(&scanner, &caps, &root)?);
        } else {
            checks.push(not_run("glass page returned and complete", "the device offers no flatbed"));
        }
        if caps.sources().contains(&Source::Feeder) {
            checks.extend(feeder(&scanner, &caps, &root)?);
        } else {
            checks.push(not_run("feeder: first page returned after the cancel", "the device offers no feeder"));
        }
        checks.push(released(&id, &name));
        Ok(Summary { started, device, checks })
    }

    fn not_run(name: &'static str, detail: &str) -> Check {
        Check { name, verdict: Verdict::NotChecked, detail: detail.to_owned() }
    }

    /// The chosen device's (id, name): the only one whose name or id contains `filter` (ignoring case), else the one the
    /// operator picks by number.
    fn choose(devices: &[(String, String)], filter: Option<String>) -> Result<(String, String), String> {
        for (number, (id, name)) in devices.iter().enumerate() {
            println!("  {}. {name} [{id}]", number + 1);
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
                _ => println!("Enter a number from 1 to {count}."),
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
        println!("{instruction}");
        if ask("Press Enter to start, or type q to stop: ")?.eq_ignore_ascii_case("q") {
            return Err("stopped by the operator".into());
        }
        Ok(())
    }

    fn scratch_folder() -> Result<PathBuf, String> {
        let root = std::env::temp_dir().join(format!("craft-wia-check-{}", Utc::now().format("%Y%m%d-%H%M%S")));
        std::fs::create_dir_all(&root).map_err(|e| format!("could not create {}: {e}", root.display()))?;
        Ok(root)
    }

    fn make_folder(root: &Path, label: &str) -> Result<PathBuf, String> {
        let folder = root.join(label);
        std::fs::create_dir_all(&folder).map_err(|e| format!("could not create {}: {e}", folder.display()))?;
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
        let completed = AtomicU32::new(0);
        let result = job.acquire_in(
            folder,
            || cancel.load(Ordering::SeqCst),
            |event| {
                if let ScanEvent::WindowsTransfer { files, .. } = event {
                    completed.fetch_max(files, Ordering::SeqCst);
                    if cancel_after_first && files >= 1 && !cancel.load(Ordering::SeqCst) {
                        cancel.store(true, Ordering::SeqCst);
                        println!("  {} a page completed ({files} so far): cancelling after it", now());
                    }
                }
            },
        );
        Ok(Run { result, cancelled: cancel.load(Ordering::SeqCst), completed: completed.load(Ordering::SeqCst) })
    }

    /// A source that could not be scanned at all: its line is a FAIL, and the run goes on to the rest.
    fn unscanned(name: &'static str, message: String) -> Check {
        Check { name, verdict: Verdict::Fail, detail: message }
    }

    fn glass(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Check, String> {
        pause("Place one page face down on the glass.")?;
        Ok(glass_scan(scanner, caps, root).unwrap_or_else(|message| unscanned("glass page returned and complete", message)))
    }

    fn glass_scan(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Check, String> {
        let settings = settings_for(caps, Source::Glass)?;
        println!("{} glass scan: {:?}, {} dpi, {:?}", now(), settings.colour, settings.dpi, settings.paper);
        let run = scan_once(scanner, settings, &make_folder(root, "glass")?, false)?;
        println!("  completed files reported by the driver: {}", run.completed);
        let check = match &run.result {
            Ok(scan) => {
                print_warning(scan.warning.as_deref());
                println!("  returned {} page(s); stop: {:?}", scan.files.len(), scan.stop);
                if scan.files.is_empty() {
                    Check { name: "glass page returned and complete", verdict: Verdict::Fail, detail: "no page was returned".into() }
                } else {
                    let (verdict, detail) = judge(&scan.files);
                    Check { name: "glass page returned and complete", verdict, detail }
                }
            }
            Err(error) => Check { name: "glass page returned and complete", verdict: Verdict::Fail, detail: error.to_string() },
        };
        println!("{} glass scan ended", now());
        Ok(check)
    }

    fn feeder(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Vec<Check>, String> {
        pause("Load at least three pages face up in the feeder. The scan is cancelled after the first page completes.")?;
        Ok(feeder_scan(scanner, caps, root).unwrap_or_else(|message| vec![unscanned(FEEDER_FIRST_PAGE, message)]))
    }

    fn feeder_scan(scanner: &WindowsScanner, caps: &Capabilities, root: &Path) -> Result<Vec<Check>, String> {
        let settings = settings_for(caps, Source::Feeder)?;
        let folder = make_folder(root, "feeder")?;
        println!("{} feeder scan: {:?}, {} dpi, {:?}", now(), settings.colour, settings.dpi, settings.paper);
        let run = scan_once(scanner, settings, &folder, true)?;
        println!("{} feeder scan ended; completed files reported by the driver: {}", now(), run.completed);
        wait_for_scan_folders(&folder);
        let mut checks = vec![first_page(&run)];
        if let Ok(scan) = &run.result {
            print_warning(scan.warning.as_deref());
            println!("  returned {} page(s); stop: {:?}", scan.files.len(), scan.stop);
            let (verdict, detail) = if scan.files.is_empty() { (Verdict::Fail, "no page was returned".to_owned()) } else { judge(&scan.files) };
            checks.push(Check { name: "feeder: returned pages complete", verdict, detail });
        }
        checks.push(kept_for_recovery_check(&folder));
        checks.push(folders_free(&folder));
        Ok(checks)
    }

    /// Wait, for up to `SETTLE_LIMIT`, while a `craft-scan-` folder under `folder` is still in use: a job whose stop is
    /// unconfirmed keeps its folder until its watcher lets go. Reports the wait every `PROGRESS_EVERY`. Returns when none
    /// is in use or the limit is reached; `folders_free` then reports any still in use.
    fn wait_for_scan_folders(folder: &Path) {
        let started = Instant::now();
        let mut next_report = PROGRESS_EVERY;
        loop {
            let busy = named_in(folder, "craft-scan-").iter().filter(|scan| windows_scan::scan_folder_in_use(scan)).count();
            let elapsed = started.elapsed();
            if busy == 0 || elapsed >= SETTLE_LIMIT {
                return;
            }
            if elapsed >= next_report {
                println!("{} still waiting: {busy} scan folder(s) in use after {} s", now(), elapsed.as_secs());
                next_report += PROGRESS_EVERY;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    fn first_page(run: &Run) -> Check {
        let (verdict, detail) = match &run.result {
            Err(error) => (Verdict::Fail, error.to_string()),
            Ok(scan) if !run.cancelled => {
                (Verdict::Fail, format!("no page completed, so the cancel was never sent; {} page(s) returned", scan.files.len()))
            }
            Ok(scan) if scan.files.is_empty() => (Verdict::Fail, "no page was returned".to_owned()),
            Ok(scan) if scan.stop != Some(StopOutcome::Cancelled) => {
                (Verdict::Fail, format!("{} page(s) returned, but the stop is {:?}, not a confirmed cancel", scan.files.len(), scan.stop))
            }
            Ok(scan) => (Verdict::Pass, format!("{} page(s) returned, stop: {:?}", scan.files.len(), scan.stop)),
        };
        Check { name: FEEDER_FIRST_PAGE, verdict, detail }
    }

    /// Whether the pages kept for recovery are whole. Without a `craft-recovery-` folder nothing was kept to check.
    fn kept_for_recovery_check(folder: &Path) -> Check {
        let name = "feeder: kept for recovery complete (no incomplete page offered)";
        let folders = named_in(folder, "craft-recovery-");
        if folders.is_empty() {
            return Check { name, verdict: Verdict::NotChecked, detail: "no recovery folder was made, so nothing was kept to check".to_owned() };
        }
        match kept_for_recovery(&folders) {
            Ok(retained) => {
                println!("Kept for recovery: {} file(s)", retained.len());
                let (verdict, detail) = if retained.is_empty() {
                    (Verdict::Pass, "no page was kept for recovery".to_owned())
                } else {
                    judge(&retained)
                };
                Check { name, verdict, detail }
            }
            Err(message) => Check { name, verdict: Verdict::Fail, detail: format!("could not read the recovery folder: {message}") },
        }
    }

    /// The files kept for recovery in the given `craft-recovery-` folders.
    fn kept_for_recovery(folders: &[PathBuf]) -> Result<Vec<Page>, String> {
        let mut pages = Vec::new();
        for folder in folders {
            pages.extend(read_folder(folder)?);
        }
        Ok(pages)
    }

    /// Whether every scan folder under `root` has been released by its job.
    fn folders_free(root: &Path) -> Check {
        let folders = named_in(root, "craft-scan-");
        let busy: Vec<String> = folders.iter().filter(|folder| windows_scan::scan_folder_in_use(folder)).map(|folder| display_name(folder)).collect();
        let (verdict, detail) = if busy.is_empty() {
            (Verdict::Pass, format!("{} scan folder(s), none in use", folders.len()))
        } else {
            (Verdict::Fail, format!("still in use: {}", busy.join(", ")))
        };
        Check { name: "feeder: scan folder released after the job ended", verdict, detail }
    }

    /// Whether the device opens again, which needs its job's lease to be released.
    fn released(id: &str, name: &str) -> Check {
        let check_name = "device released after the scans";
        match WindowsScanner::open(id, name) {
            Ok(_) => Check { name: check_name, verdict: Verdict::Pass, detail: "the device opens again".into() },
            Err(error) => Check { name: check_name, verdict: Verdict::Fail, detail: format!("the device did not open again: {error}") },
        }
    }

    fn print_warning(warning: Option<&str>) {
        if let Some(text) = warning {
            println!("  warning: {text}");
        }
    }

    /// Print each page with its size, SHA-256 and whether its file ends whole, and give the verdict on them all.
    fn judge(pages: &[Page]) -> (Verdict, String) {
        let mut verdict = Verdict::Pass;
        for (name, bytes) in pages {
            let (format, whole) = complete(bytes);
            let state = match whole {
                Some(true) => "ends whole",
                Some(false) => "INCOMPLETE",
                None => "format not checked",
            };
            println!("  {name}  {} bytes  sha256 {}  {format}  {state}", bytes.len(), sha256_hex(bytes));
            verdict = match (verdict, whole) {
                (_, Some(false)) => Verdict::Fail,
                (Verdict::Pass, None) => Verdict::NotChecked,
                (current, _) => current,
            };
        }
        let detail = format!("{} page(s); each shown above with its SHA-256", pages.len());
        (verdict, detail)
    }

    /// The format of a file, and whether it ends as a whole image or document (`None` for a format not read here).
    fn complete(bytes: &[u8]) -> (&'static str, Option<bool>) {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            ("PNG", Some(bytes.ends_with(b"IEND\xaeB`\x82")))
        } else if bytes.starts_with(&[0xff, 0xd8]) {
            ("JPEG", Some(bytes.ends_with(&[0xff, 0xd9])))
        } else if bytes.starts_with(b"%PDF") {
            let tail = &bytes[bytes.len().saturating_sub(1024)..];
            ("PDF", Some(tail.windows(5).any(|window| window == b"%%EOF")))
        } else {
            ("unknown", None)
        }
    }

    fn named_in(root: &Path, prefix: &str) -> Vec<PathBuf> {
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && display_name(path).starts_with(prefix))
            .collect()
    }

    fn display_name(path: &Path) -> String {
        path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
    }

    fn read_folder(folder: &Path) -> Result<Vec<Page>, String> {
        let mut pages = Vec::new();
        for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_file() {
                let bytes = std::fs::read(entry.path()).map_err(|e| e.to_string())?;
                pages.push((display_name(&entry.path()), bytes));
            }
        }
        pages.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(pages)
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

    fn print_summary(summary: &Summary) {
        println!();
        println!("=== WIA hardware check (paste into the PR) ===");
        println!("Started (UTC):  {}", summary.started);
        println!("Finished (UTC): {}", now());
        println!("Device: {}", summary.device);
        for check in &summary.checks {
            println!("{:<12}{}: {}", check.verdict.word(), check.name, check.detail);
        }
        println!("RESULT: {}", overall(&summary.checks));
        println!("=== end ===");
    }

    /// The SHA-256 of `data` as lowercase hex (FIPS 180-4), in whole blocks and a padded tail.
    fn sha256_hex(data: &[u8]) -> String {
        let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
        let (blocks, tail) = data.as_chunks::<64>();
        for block in blocks {
            compress(&mut h, block);
        }
        // The 0x80 byte, zeros, then the length in bits: one final block, or two when the tail leaves no room for the length.
        let mut last = [0u8; 128];
        last[..tail.len()].copy_from_slice(tail);
        last[tail.len()] = 0x80;
        let end = if tail.len() < 56 { 64 } else { 128 };
        let bits = (data.len() as u64).wrapping_mul(8);
        last[end - 8..end].copy_from_slice(&bits.to_be_bytes());
        for block in last[..end].as_chunks::<64>().0 {
            compress(&mut h, block);
        }
        h.iter().map(|word| format!("{word:08x}")).collect()
    }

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
