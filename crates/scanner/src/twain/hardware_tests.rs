//! A real TWAIN driver, end to end (RFC-0137 §2.4.3). Opt-in, as it loads the installed TWAIN manager and the named
//! driver and scans: `--features twain-hardware-tests`, with
//!
//! - `CRAFT_TWAIN_DEVICE`: part of the driver's product name, matching exactly one installed driver;
//! - a page on the glass, and at least two sheets in the feeder, for the cancelled feeder scan. The recovery scan is
//!   of the glass, else, where the driver refuses it for sheets it senses in the feeder, of those sheets.
//!
//! The test is ignored unless asked for, as `--all-features` builds include it: run it with `--ignored`. Build for the
//! driver's width: a 32-bit driver needs `--target i686-pc-windows-msvc`. Run with `--nocapture` to see each step and
//! the summary block, which is for the pull request and also comes when a step fails. The steps share one process and
//! one marker, so they are one test.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::tests::MANAGER_LOADS;
use super::*;
use crate::Paper;

/// Whether the TWAIN manager is loaded in this process, as Windows lists the process's modules.
fn manager_loaded() -> bool {
    let pid = std::process::id().to_string();
    let listed = std::process::Command::new("tasklist")
        .args(["/m", "TWAINDSM.dll", "/fi", &format!("PID eq {pid}"), "/fo", "csv", "/nh"])
        .output()
        .expect("tasklist runs");
    String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
}

/// Settings the driver offers for `source`: 200 dpi where offered, Letter where offered.
fn settings_for(capabilities: &Capabilities, source: Source) -> Settings {
    let colour = *capabilities.colours(source).first().unwrap_or_else(|| panic!("the driver offers no colour for {source:?}"));
    let offered = capabilities.resolutions(source, colour);
    let dpi = if offered.contains(&200) { 200 } else { *offered.iter().find(|&&d| d >= 150).or(offered.first()).expect("a resolution") };
    let papers = capabilities.papers(source, colour, dpi);
    let paper = if papers.contains(&Paper::Letter) { Paper::Letter } else { *papers.first().expect("a paper size") };
    let settings = Settings::new(source, dpi, colour, paper);
    assert!(capabilities.supports(settings), "{settings:?} is not offered");
    settings
}

/// A page file as `bmp` writes it: a BMP header whose stated size is the file's.
fn readable(file: &[u8]) -> bool {
    file.len() > 54 && file.starts_with(b"BM") && u32::from_le_bytes([file[2], file[3], file[4], file[5]]) as usize == file.len()
}

/// Whether a glass scan was refused for paper the driver senses in its feeder, and not for another reason.
fn feeder_in_the_way(error: &ScanError) -> bool {
    error.kind() == ErrorKind::Unsupported && error.message() == FEEDER_HOLDS_PAPER
}

/// Wait out the device's rest after a cancelled job, as a person retrying would.
fn rested(key: &str) {
    let deadline = Instant::now() + Duration::from_secs(150);
    loop {
        match guard::lease(key) {
            Ok(lease) => return lease.unused(),
            Err(e) if e.kind() == ErrorKind::Resting && Instant::now() < deadline => std::thread::sleep(Duration::from_secs(1)),
            Err(e) => panic!("the device did not become free: {e}"),
        }
    }
}

/// What the run showed: each step's line as it passes, and each try that failed, and all of them again in the summary
/// block.
#[derive(Default)]
struct Receipt {
    device: Option<String>,
    settings: Vec<Settings>,
    /// Each scan, and how many pages it returned.
    pages: Vec<(String, usize)>,
    /// Whether one of them was of the glass, which a driver that senses paper in its feeder may refuse throughout.
    glass: bool,
    passed: usize,
    lines: Vec<String>,
}

impl Receipt {
    fn tell(&mut self, line: String) {
        println!("{line}");
        self.lines.push(line);
    }

    fn pass(&mut self, step: String) {
        self.passed += 1;
        self.tell(format!("PASS {}. {step}", self.passed));
    }

    /// Count the pages of a scan that ended as its step asks.
    fn count(&mut self, what: &str, scan: &TwainScan) {
        self.pages.push((format!("{what} ({:?})", scan.source), scan.files.len()));
        self.glass |= scan.source == Source::Glass;
    }

    /// The block to paste into the pull request, with why the run stopped when it did. A failure may name a path under
    /// the temporary folder, which names the user.
    fn print(&self, failure: Option<&str>) {
        let commit = std::process::Command::new("git")
            .args(["describe", "--always", "--dirty", "--abbrev=40", "--exclude=*"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .ok()
            .filter(|git| git.status.success())
            .map(|git| String::from_utf8_lossy(&git.stdout).trim().to_owned());
        println!("\n=== TWAIN hardware check (paste into the PR) ===");
        println!("Revision: {}", commit.as_deref().unwrap_or("not recorded"));
        println!("Platform: {} {}", std::env::consts::OS, std::env::consts::ARCH);
        println!("Device:   {}", self.device.as_deref().unwrap_or("not opened"));
        println!("Driver:   {}-bit TWAIN", usize::BITS);
        for Settings { source, dpi, colour, paper, straighten } in &self.settings {
            println!("Settings: {source:?}: {dpi} dpi, {colour:?}, {paper:?}, straighten {straighten}");
        }
        for (scan, pages) in &self.pages {
            println!("Pages:    {scan}: {pages}");
        }
        self.lines.iter().for_each(|line| println!("{line}"));
        let result = match failure {
            Some(failure) => {
                let shown = failure.replace(&*std::env::temp_dir().to_string_lossy(), "<temp folder>\\");
                println!("FAIL {}. {shown}", self.passed + 1);
                "FAIL"
            }
            None if self.glass => "PASS",
            None => {
                println!("NOT CHECKED a page from the glass: the driver refused it while it sensed paper in the feeder");
                "PASS WITH UNCHECKED ITEMS"
            }
        };
        println!("RESULT: {result}\n=== end ===");
    }
}

/// A scan's pages and what came with them, as a step's line names them.
fn told(scan: &TwainScan) -> String {
    let warning = scan.warning.as_deref().unwrap_or("none");
    format!("{} page(s) from {:?} at {} dpi, warning: {warning}", scan.files.len(), scan.source, scan.dpi)
}

#[test]
#[ignore = "requires a TWAIN driver, its scanner and CRAFT_TWAIN_DEVICE"]
fn a_real_twain_driver_lists_opens_scans_cancels_and_recovers_under_its_crash_marker() {
    let _slot = super::tests::slot_tests();
    let wanted = std::env::var("CRAFT_TWAIN_DEVICE").expect("set CRAFT_TWAIN_DEVICE to part of the driver's product name");
    let mut receipt = Receipt::default();
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| steps(&wanted, &mut receipt)));
    let failure = ended.as_ref().err().map(|panic| {
        let text = panic.downcast_ref::<String>().map(String::as_str).or_else(|| panic.downcast_ref::<&str>().copied());
        text.unwrap_or("a panic without a message")
    });
    receipt.print(failure);
    if let Err(panic) = ended {
        std::panic::resume_unwind(panic);
    }
}

/// The scan after a cancel, the source it asked for, and which try of it that was and how long after the cancel: of the
/// glass, or, where the driver refuses that for sheets it senses in the feeder, of those sheets. A scanner may still be
/// clearing its feeder after the rest, when its driver reports an error and not which. As a person would, this then
/// tries again after the next rest, twice at most, and tells each try.
fn after_the_cancel(
    scanner: &TwainScanner,
    glass: Settings,
    feeder: Settings,
    receipt: &mut Receipt,
) -> (Result<TwainScan, ScanError>, Source, String) {
    let stopped = Instant::now();
    let mut tries = 1;
    loop {
        rested(&scanner.key);
        let when = format!("try {tries}, {} s after the cancel", stopped.elapsed().as_secs());
        let (scan, source) = match scanner.prepare(glass).and_then(|p| p.acquire(|| false, |_| {})) {
            Err(e) if feeder_in_the_way(&e) => (scanner.prepare(feeder).unwrap().acquire(|| false, |_| {}), Source::Feeder),
            glass_scan => (glass_scan, Source::Glass),
        };
        match scan {
            Err(e) if tries < 3 && e.message().starts_with(UNNAMED) => {
                receipt.tell(format!("       next scan, {when} ({source:?}): {e}"));
                tries += 1;
            }
            scan => return (scan, source, when),
        }
    }
}

/// The five steps with the driver whose name holds `wanted`; the first one that fails panics and ends the run.
fn steps(wanted: &str, receipt: &mut Receipt) {
    let dir = tempfile::tempdir().unwrap();
    let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
    let loads = || MANAGER_LOADS.load(Ordering::Relaxed);

    // 1. A marker planted as a run that stopped with this driver loaded: nothing loads, and the person is named the driver.
    std::fs::write(marker.path(), format!("driver\n{wanted}\n")).unwrap();
    let before = loads();
    let listing = installed(&marker).expect_err("listing refused");
    assert_eq!(listing.kind(), ErrorKind::ConfirmReload, "{listing}");
    assert!(listing.message().contains(wanted), "{listing}");
    assert_eq!(TwainScanner::open(wanted, &marker).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    assert_eq!(loads(), before, "a refused call loaded the manager");
    assert!(!manager_loaded(), "the TWAIN manager is loaded in this process");
    receipt.pass("planted marker: listing and opening refused, manager not loaded".into());

    // 2. Only the person's confirmation lets loading go ahead.
    let shown = marker.left_over().unwrap().expect("the planted marker is shown");
    marker.confirm_reload(&shown).unwrap();
    assert_eq!(marker.left_over().unwrap(), None);
    let drivers = installed(&marker).expect("the drivers are listed");
    let matching: Vec<_> = drivers.iter().filter(|d| d.name.contains(wanted)).collect();
    let [driver] = matching.as_slice() else { panic!("{} drivers match {wanted:?}: {drivers:?}", matching.len()) };
    assert_eq!(marker.left_over().unwrap(), None, "listing left the marker");
    let (scanner, capabilities) = TwainScanner::open(&driver.name, &marker).expect("the driver opens");
    assert_eq!(marker.left_over().unwrap(), None, "opening left the marker");
    receipt.device = Some(format!("{} ({})", driver.name, driver.manufacturer));
    receipt.pass(format!("reload confirmed: {} driver(s) listed, this one opened, sources {:?}", drivers.len(), capabilities.sources()));

    // 3. While the feeder holds paper, a driver that detects feeder paper refuses a glass scan before starting
    // (because such a driver may scan the feeder instead), while a driver without feeder paper detection scans the
    // glass's single page cleanly; either way the marker clears.
    let glass = settings_for(&capabilities, Source::Glass);
    receipt.settings.push(glass);
    match scanner.prepare(glass).and_then(|p| p.acquire(|| false, |_| {})) {
        Err(refused) => {
            assert!(feeder_in_the_way(&refused), "{refused}");
            receipt.pages.push(("glass scan, refused".into(), 0));
            receipt.pass(format!("glass scan with paper in the feeder: refused before it started: {refused}"));
        }
        Ok(scan) => {
            assert!(!scan.files.is_empty() && scan.files.iter().all(|(_, f)| readable(f)), "unreadable glass page");
            assert_eq!(scan.files.len(), 1, "{} glass pages with paper in the feeder", scan.files.len());
            assert_eq!(scan.source, Source::Glass, "the page of a glass scan is named as from {:?}", scan.source);
            assert_eq!((scan.stop, scan.failure), (None, None), "warning {:?}", scan.warning);
            receipt.count("glass scan", &scan);
            receipt.pass(format!("glass scan with paper in the feeder: {}", told(&scan)));
        }
    }
    assert_eq!(marker.left_over().unwrap(), None, "step 3 left the marker");

    // 4. A feeder scan cancelled after its first page keeps that page, the driver confirms the stop, and the marker clears.
    let feeder = settings_for(&capabilities, Source::Feeder);
    receipt.settings.push(feeder);
    let stop = AtomicBool::new(false);
    let cancelled = scanner.prepare(feeder).unwrap().acquire(
        || stop.load(Ordering::Acquire),
        |event| {
            if matches!(event, ScanEvent::ImagesScanned(n) if n > 0) {
                stop.store(true, Ordering::Release);
            }
        },
    );
    // First that a page arrived, with the scan's own reason when none did: without one nothing was cancelled.
    let ended = cancelled.as_ref().map_or_else(ToString::to_string, |_| "it ended without an error".into());
    assert!(stop.load(Ordering::Acquire), "no page arrived from the feeder, which needs two or more sheets: {ended}");
    let cancelled = cancelled.expect("the page received before the cancel is kept");
    assert!(!cancelled.files.is_empty() && cancelled.files.iter().all(|(_, f)| readable(f)), "unreadable kept page");
    // A single sheet is the likely mistake: its scan is over before the cancel can stop it.
    assert!(cancelled.stop != Some(StopOutcome::Completed), "the scan was over before the cancel reached it: load two or more sheets");
    assert_eq!(cancelled.stop, Some(StopOutcome::Cancelled), "the driver did not confirm the cancel, warning {:?}", cancelled.warning);
    assert_eq!(cancelled.source, Source::Feeder, "the pages of a feeder scan are named as from {:?}", cancelled.source);
    assert_eq!(marker.left_over().unwrap(), None, "a clean cancel left the marker");
    receipt.count("cancelled scan", &cancelled);
    receipt.pass(format!("feeder scan cancelled after its first page, which the driver confirmed: kept {}", told(&cancelled)));

    // 5. After the device's rest, the next scan starts normally: a glass scan returns the glass's one page, unless the
    // driver senses sheets the cancel left in the feeder. It then refuses the glass, as in step 3, and a feeder scan
    // takes them.
    let (again, source, when) = after_the_cancel(&scanner, glass, feeder, receipt);
    let again = again.unwrap_or_else(|e| panic!("next scan, {when} ({source:?}): {e}"));
    assert!(!again.files.is_empty() && again.files.iter().all(|(_, f)| readable(f)), "unreadable recovery page");
    assert!(source != Source::Glass || again.files.len() == 1, "{} recovery glass pages", again.files.len());
    assert_eq!(again.source, source, "the recovery pages are named as from {:?}", again.source);
    assert_eq!((again.stop, again.failure), (None, None), "warning {:?}", again.warning);
    assert_eq!(marker.left_over().unwrap(), None, "the recovery scan left the marker");
    receipt.count("next scan", &again);
    receipt.pass(format!("next scan, {when}: {}", told(&again)));
}
