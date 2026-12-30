//! A real TWAIN driver, end to end (RFC-0137 §2.4.3). Opt-in, as it loads the installed TWAIN manager and the named
//! driver and scans: `--features twain-hardware-tests`, with
//!
//! - `CRAFT_TWAIN_DEVICE`: part of the driver's product name, matching exactly one installed driver;
//! - a page on the glass, and at least two sheets in the feeder, for the cancelled feeder scan. The recovery scan is
//!   of the glass, else, where the driver refuses it for sheets it senses in the feeder, of those sheets.
//!
//! The test is ignored unless asked for, as `--all-features` builds include it: run it with `--ignored`. Build for the
//! driver's width: a 32-bit driver needs `--target i686-pc-windows-msvc`. Run with `--nocapture` to see each step. The
//! steps share one process and one marker, so they are one test.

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

#[test]
#[ignore = "requires a TWAIN driver, its scanner and CRAFT_TWAIN_DEVICE"]
fn a_real_twain_driver_lists_opens_scans_cancels_and_recovers_under_its_crash_marker() {
    let _slot = super::tests::slot_tests();
    let wanted = std::env::var("CRAFT_TWAIN_DEVICE").expect("set CRAFT_TWAIN_DEVICE to part of the driver's product name");
    let dir = tempfile::tempdir().unwrap();
    let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
    let loads = || MANAGER_LOADS.load(Ordering::Relaxed);

    // 1. A marker planted as a run that stopped with this driver loaded: nothing loads, and the person is named the driver.
    std::fs::write(marker.path(), format!("driver\n{wanted}\n")).unwrap();
    let before = loads();
    let listing = installed(&marker).expect_err("listing refused");
    assert_eq!(listing.kind(), ErrorKind::ConfirmReload, "{listing}");
    assert!(listing.message().contains(&wanted), "{listing}");
    assert_eq!(TwainScanner::open(&wanted, &marker).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    assert_eq!(loads(), before, "a refused call loaded the manager");
    assert!(!manager_loaded(), "the TWAIN manager is loaded in this process");
    println!("1. planted marker: listing and opening refused, manager not loaded");

    // 2. Only the person's confirmation lets loading go ahead.
    let shown = marker.left_over().unwrap().expect("the planted marker is shown");
    marker.confirm_reload(&shown).unwrap();
    assert_eq!(marker.left_over().unwrap(), None);
    let drivers = installed(&marker).expect("the drivers are listed");
    let matching: Vec<_> = drivers.iter().filter(|d| d.name.contains(&wanted)).collect();
    let [driver] = matching.as_slice() else { panic!("{} drivers match {wanted:?}: {drivers:?}", matching.len()) };
    assert_eq!(marker.left_over().unwrap(), None, "listing left the marker");
    let (scanner, capabilities) = TwainScanner::open(&driver.name, &marker).expect("the driver opens");
    assert_eq!(marker.left_over().unwrap(), None, "opening left the marker");
    println!("2. confirmed; listed {} drivers, opened {:?}, sources {:?}", drivers.len(), driver.name, capabilities.sources());

    // 3. While the feeder holds paper, a driver that detects feeder paper refuses a glass scan before starting
    // (because such a driver may scan the feeder instead), while a driver without feeder paper detection scans the
    // glass's single page cleanly; either way the marker clears.
    let glass = settings_for(&capabilities, Source::Glass);
    match scanner.prepare(glass).and_then(|p| p.acquire(|| false, |_| {})) {
        Err(refused) => {
            assert!(feeder_in_the_way(&refused), "{refused}");
            println!("3. glass {glass:?} with paper in the feeder refused: {refused}");
        }
        Ok(scan) => {
            assert!(!scan.files.is_empty() && scan.files.iter().all(|(_, f)| readable(f)), "unreadable glass page");
            assert_eq!(scan.files.len(), 1, "{} glass pages with paper in the feeder", scan.files.len());
            assert_eq!(scan.source, Source::Glass, "the page of a glass scan is named as from {:?}", scan.source);
            assert_eq!((scan.stop, scan.failure), (None, None), "warning {:?}", scan.warning);
            println!("3. glass {glass:?}: {} page(s), {} dpi, warning {:?}", scan.files.len(), scan.dpi, scan.warning);
        }
    }
    assert_eq!(marker.left_over().unwrap(), None, "step 3 left the marker");

    // 4. A feeder scan cancelled after its first page keeps that page, the driver confirms the stop, and the marker clears.
    let feeder = settings_for(&capabilities, Source::Feeder);
    let stop = AtomicBool::new(false);
    let cancelled = scanner
        .prepare(feeder)
        .unwrap()
        .acquire(
            || stop.load(Ordering::Acquire),
            |event| {
                if matches!(event, ScanEvent::ImagesScanned(n) if n > 0) {
                    stop.store(true, Ordering::Release);
                }
            },
        )
        .expect("the page received before the cancel is kept");
    assert!(stop.load(Ordering::Acquire), "no page arrived before the scan ended: load two or more sheets");
    assert!(!cancelled.files.is_empty() && cancelled.files.iter().all(|(_, f)| readable(f)), "unreadable kept page");
    assert_eq!(cancelled.stop, Some(StopOutcome::Cancelled), "warning {:?}", cancelled.warning);
    assert_eq!(cancelled.source, Source::Feeder);
    assert_eq!(marker.left_over().unwrap(), None, "a clean cancel left the marker");
    println!("4. feeder {feeder:?} cancelled: kept {} page(s), stop {:?}, warning {:?}", cancelled.files.len(), cancelled.stop, cancelled.warning);

    // 5. After the device's rest, the next scan starts normally: a glass scan returns the glass's one page, unless the
    // driver senses sheets the cancel left in the feeder. It then refuses the glass, as in step 3, and a feeder scan
    // takes them.
    rested(&scanner.key);
    let (again, source) = match scanner.prepare(glass).and_then(|p| p.acquire(|| false, |_| {})) {
        Err(e) if feeder_in_the_way(&e) => (scanner.prepare(feeder).unwrap().acquire(|| false, |_| {}), Source::Feeder),
        glass_scan => (glass_scan, Source::Glass),
    };
    let again = again.expect("the recovery scan runs");
    assert!(!again.files.is_empty() && again.files.iter().all(|(_, f)| readable(f)), "unreadable recovery page");
    assert!(source != Source::Glass || again.files.len() == 1, "{} recovery glass pages", again.files.len());
    assert_eq!(again.source, source, "the recovery pages are named as from {:?}", again.source);
    assert_eq!((again.stop, again.failure), (None, None), "warning {:?}", again.warning);
    assert_eq!(marker.left_over().unwrap(), None, "the recovery scan left the marker");
    println!("5. recovery {source:?} scan: {} page(s), {} dpi, warning {:?}", again.files.len(), again.dpi, again.warning);
}
