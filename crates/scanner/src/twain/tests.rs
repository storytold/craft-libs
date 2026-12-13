use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::*;
use crate::Paper;

/// A packed DIB of `width` by `height` pixels at `bits` per pixel, with a full palette when it has one.
fn dib(width: i32, height: i32, bits: u16) -> Vec<u8> {
    let palette = if bits <= 8 { 1usize << bits } else { 0 };
    let row = (width as usize * usize::from(bits)).div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.resize(40 + palette * 4 + row * height.unsigned_abs() as usize, 0x5a);
    out
}

/// A driver whose capabilities are a table: a missing entry is unsupported, a setting is taken when `accepts` says so.
struct Caps {
    values: HashMap<u16, Container>,
    accepts: fn(u16, u32) -> Option<bool>,
    area: (f64, f64),
}

impl Negotiate for Caps {
    fn get(&mut self, cap: u16, _current: bool) -> Result<Container, ScanError> {
        self.values.get(&cap).cloned().ok_or_else(|| "unsupported".into())
    }
    fn set(&mut self, cap: u16, _item_type: u16, value: u32) -> Result<bool, ScanError> {
        let taken = (self.accepts)(cap, value).ok_or("unsupported")?;
        if taken {
            self.values.insert(cap, Container::One(value));
        }
        Ok(taken)
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<(f64, f64), ScanError> {
        Ok((width.min(self.area.0), height.min(self.area.1)))
    }
}

fn sheet_feeder() -> Caps {
    let values = HashMap::from([
        (CAP_FEEDERENABLED, Container::One(1)),
        (CAP_DUPLEX, Container::One(0)),
        (ICAP_PHYSICALWIDTH, Container::One(fix32(8.5))),
        (ICAP_PHYSICALHEIGHT, Container::One(fix32(14.0))),
        (ICAP_XRESOLUTION, Container::Range { min: fix32(100.0), max: fix32(600.0), step: fix32(100.0) }),
    ]);
    let accepts = |cap, value| match cap {
        // A sheet feeder cannot turn its feeder off.
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => None,
        // It rounds 300 dpi down to 290.
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    Caps { values, accepts, area: (8.5, 14.0) }
}

#[test]
fn a_sheet_feeder_offers_its_feeder_only_and_the_usual_resolutions_its_range_reaches() {
    let profiles = probe(&mut sheet_feeder());
    let caps = Capabilities { model: "feeder".into(), profiles };
    assert_eq!(caps.sources(), [Source::Feeder], "no glass and no second side");
    let offered = caps.resolutions(Source::Feeder, Colour::Gray);
    assert!(offered.contains(&300) && offered.contains(&600));
    assert!(offered.iter().all(|dpi| (100..=600).contains(dpi) && dpi % 100 == 0), "{offered:?}");
}

#[test]
fn a_setting_the_driver_would_change_is_refused_before_scanning() {
    let mut driver = sheet_feeder();
    let refused = configure(&mut driver, Settings::new(Source::Feeder, 300, Colour::Gray, Paper::Letter));
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("300")));
    let mut driver = sheet_feeder();
    driver.area = (8.5, 11.0);
    let cut_off = configure(&mut driver, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Legal));
    assert!(cut_off.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "the bottom of a legal page would be lost");
    let mut driver = sheet_feeder();
    driver.values.insert(CAP_FEEDERLOADED, Container::One(0));
    let empty = configure(&mut driver, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter));
    assert!(empty.is_err_and(|e| e.kind() == ErrorKind::FeederEmpty));
    assert!(configure(&mut sheet_feeder(), Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).is_ok());
}

#[test]
fn a_feeder_scan_asks_the_driver_to_straighten_its_pages_and_says_whether_it_agreed() {
    let feeder = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter);
    let mut willing = sheet_feeder();
    assert_eq!(configure(&mut willing, feeder).ok(), Some(Deskew::Accepted));
    assert_eq!(willing.values.get(&ICAP_AUTOMATICDESKEW), Some(&Container::One(1)));
    // Asked not to straighten, the driver's straightening is turned off and the pages arrive as fed.
    assert_eq!(configure(&mut willing, feeder.with_straightening(false)).ok(), Some(Deskew::NotAsked));
    assert_eq!(willing.values.get(&ICAP_AUTOMATICDESKEW), Some(&Container::One(0)));
    let mut unable = sheet_feeder();
    unable.accepts = |cap, value| match cap {
        ICAP_AUTOMATICDESKEW | CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    assert_eq!(configure(&mut unable, feeder).ok(), Some(Deskew::Unavailable), "a driver without deskew still scans");
    let mut desk = sheet_feeder();
    desk.accepts = |cap, value| match cap {
        CAP_DUPLEXENABLED => None,
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    desk.values.insert(ICAP_AUTOMATICDESKEW, Container::One(1));
    assert_eq!(configure(&mut desk, Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter)).ok(), Some(Deskew::NotAsked));
    assert_eq!(desk.values.get(&ICAP_AUTOMATICDESKEW), Some(&Container::One(0)), "a remembered setting is turned off for the glass");
}

/// Stands for the scan area in a [`Ruled`] driver's rule.
const FRAME: u16 = 0;

/// A driver that changes its own settings by `rule` after each one the application sets, as real drivers tie
/// settings together.
struct Ruled {
    caps: Caps,
    rule: fn(&mut HashMap<u16, Container>, u16, u32),
}

impl Negotiate for Ruled {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        self.caps.get(cap, current)
    }
    fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
        let taken = self.caps.set(cap, item_type, value);
        (self.rule)(&mut self.caps.values, cap, value);
        taken
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<(f64, f64), ScanError> {
        let taken = self.caps.set_area(width, height);
        (self.rule)(&mut self.caps.values, FRAME, 0);
        taken
    }
}

/// A sheet feeder that answers a deskew request with TWRC_CHECKSTATUS (`Ok(false)`), leaving its rule to decide.
fn checking(rule: fn(&mut HashMap<u16, Container>, u16, u32)) -> Ruled {
    let mut caps = sheet_feeder();
    caps.accepts = |cap, value| match cap {
        ICAP_AUTOMATICDESKEW => Some(false),
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    Ruled { caps, rule }
}

fn feeder_scan() -> Settings {
    Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)
}

#[test]
fn a_driver_that_asks_to_be_checked_counts_as_straightening_only_when_its_setting_reads_true() {
    let mut took_it = checking(|values, cap, value| {
        if cap == ICAP_AUTOMATICDESKEW {
            values.insert(cap, Container::One(value));
        }
    });
    assert_eq!(configure(&mut took_it, feeder_scan()).ok(), Some(Deskew::Accepted));
    let mut kept_it_off = checking(|_, _, _| {});
    assert_eq!(configure(&mut kept_it_off, feeder_scan()).ok(), Some(Deskew::Unavailable));
}

#[test]
fn a_driver_that_straightens_only_pages_of_undefined_size_is_told_the_size_may_be_undefined() {
    let needs_it = |values: &mut HashMap<u16, Container>, cap, value| {
        if cap == ICAP_AUTOMATICDESKEW && values.get(&ICAP_UNDEFINEDIMAGESIZE) == Some(&Container::One(1)) {
            values.insert(cap, Container::One(value));
        }
    };
    let mut driver = checking(needs_it);
    assert_eq!(configure(&mut driver, feeder_scan()).ok(), Some(Deskew::Accepted));
    assert_eq!(driver.caps.values.get(&ICAP_UNDEFINEDIMAGESIZE), Some(&Container::One(1)));
    let mut never = checking(|_, _, _| {});
    assert_eq!(configure(&mut never, feeder_scan()).ok(), Some(Deskew::Unavailable));
    assert_eq!(never.caps.values.get(&ICAP_UNDEFINEDIMAGESIZE), Some(&Container::One(0)), "a retry that did not help is undone");
}

#[test]
fn a_driver_that_turns_straightening_off_for_the_chosen_size_says_so() {
    let mut driver = Ruled {
        caps: sheet_feeder(),
        rule: |values, cap, _| {
            if cap == FRAME {
                values.insert(ICAP_AUTOMATICDESKEW, Container::One(0));
            }
        },
    };
    driver.caps.accepts = |cap, value| match cap {
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    assert_eq!(configure(&mut driver, feeder_scan()).ok(), Some(Deskew::Unavailable));
}

#[test]
fn a_refusal_that_never_reaches_the_scanner_does_not_make_it_rest() {
    let capabilities = Capabilities { model: "feeder".into(), profiles: probe(&mut sheet_feeder()) };
    let scanner = TwainScanner { name: "feeder".into(), key: format!("twain-test-{}", line!()), capabilities };
    let job = scanner.prepare(Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).expect("the driver offers it");
    // Another TWAIN scan in this process holds the manager.
    let other = SESSION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let refused = job.acquire(|| false, |_| {});
    drop(other);
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy));
    let next = guard::lease(&scanner.key);
    assert!(next.is_ok(), "the scanner was never contacted, so it takes the next job at once: {:?}", next.as_ref().err());
    if let Ok(lease) = next {
        lease.finished(true);
    }
}

/// A driver that plays a script and records the triplets it was sent.
#[derive(Default)]
struct Script {
    notices: VecDeque<Notice>,
    transfers: VecDeque<Result<Transfer, ScanError>>,
    pending: VecDeque<i16>,
    log: Vec<&'static str>,
}

impl Driver for Script {
    fn enable(&mut self) -> Result<bool, ScanError> {
        self.log.push("enable");
        Ok(false)
    }
    fn wait(&mut self, _deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        if cancelled() {
            return Notice::Cancelled;
        }
        self.notices.pop_front().unwrap_or(Notice::TimedOut)
    }
    fn transfer(&mut self, _limit: usize) -> Result<Transfer, ScanError> {
        self.log.push("transfer");
        self.transfers.pop_front().unwrap_or(Err("no page".into()))
    }
    fn end_transfer(&mut self) -> Result<i16, ScanError> {
        self.log.push("end");
        Ok(self.pending.pop_front().unwrap_or(0))
    }
    fn discard(&mut self) {
        self.log.push("discard");
    }
    fn disable(&mut self) {
        self.log.push("disable");
    }
}

fn page() -> Result<Transfer, ScanError> {
    Ok(Transfer::Page { dib: dib(4, 2, 24), dpi: 200.0 })
}

/// A scanner with a glass and a feeder: its capability table and its transfer script in one driver.
struct Desk {
    caps: Caps,
    script: Script,
}

impl Negotiate for Desk {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        self.caps.get(cap, current)
    }
    fn set(&mut self, cap: u16, item_type: u16, value: u32) -> Result<bool, ScanError> {
        self.caps.set(cap, item_type, value)
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<(f64, f64), ScanError> {
        self.caps.set_area(width, height)
    }
}

impl Driver for Desk {
    fn enable(&mut self) -> Result<bool, ScanError> {
        self.script.enable()
    }
    fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        self.script.wait(deadline, cancelled)
    }
    fn transfer(&mut self, limit: usize) -> Result<Transfer, ScanError> {
        self.script.transfer(limit)
    }
    fn end_transfer(&mut self) -> Result<i16, ScanError> {
        self.script.end_transfer()
    }
    fn discard(&mut self) {
        self.script.discard()
    }
    fn disable(&mut self) {
        self.script.disable()
    }
}

#[test]
fn an_automatic_scan_takes_the_feeder_when_it_holds_paper_and_the_glass_when_it_is_empty() {
    for source in [Source::Auto, Source::AutoDuplex] {
        for (loaded, enabled) in [(1, 1), (0, 0)] {
            let mut caps = sheet_feeder();
            // Unlike a sheet feeder, this scanner can turn its feeder off and scan the glass, and scan both sides.
            caps.accepts = |cap, value| match cap {
                ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
                _ => Some(true),
            };
            caps.values.insert(CAP_FEEDERLOADED, Container::One(loaded));
            let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), ..Script::default() };
            let mut desk = Desk { caps, script };
            let settings = Settings::new(source, 200, Colour::Gray, Paper::Letter);
            let scan = scan_with(&mut desk, settings, &|| false, &|_| {}).expect("one page");
            assert_eq!(scan.files.len(), 1);
            let took = match (loaded, source) {
                (0, _) => Source::Glass,
                (_, Source::AutoDuplex) => Source::Duplex,
                _ => Source::Feeder,
            };
            assert_eq!(scan.source, took, "{source:?}, feeder loaded: {loaded}");
            assert_eq!(scan.deskew, if loaded == 1 { Deskew::Accepted } else { Deskew::NotAsked }, "only the feeder's pages are straightened");
            assert_eq!(desk.caps.values.get(&CAP_FEEDERENABLED), Some(&Container::One(enabled)), "{source:?}, feeder loaded: {loaded}");
            if loaded == 1 {
                let both = u32::from(source == Source::AutoDuplex);
                assert_eq!(desk.caps.values.get(&CAP_DUPLEXENABLED), Some(&Container::One(both)), "{source:?} scans one side or both");
            }
            assert_eq!(desk.script.log.iter().filter(|s| **s == "enable").count(), 1, "one scan, from one source");
        }
    }
}

#[test]
fn every_page_of_a_feeder_arrives_in_order_and_the_source_is_disabled() {
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: [page(), page()].into(), pending: [-1, 0].into(), ..Script::default() };
    let events = RefCell::new(Vec::new());
    let scan = run(&mut driver, &|| false, &|e| events.borrow_mut().push(e)).expect("two pages");
    assert_eq!(scan.files.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["page-0001.bmp", "page-0002.bmp"]);
    assert!(scan.warning.is_none());
    assert_eq!(events.into_inner(), [ScanEvent::ImagesScanned(1), ScanEvent::ImagesScanned(2)]);
    assert_eq!(driver.log.last(), Some(&"disable"));
}

#[test]
fn cancelling_between_pages_keeps_the_pages_received_and_discards_the_rest_before_disabling() {
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() > 2
    };
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: [page(), page()].into(), pending: [-1, -1].into(), ..Script::default() };
    let scan = run(&mut driver, &cancelled, &|_| {}).expect("the first page is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("cancelled")));
    let order = |step| driver.log.iter().position(|s| *s == step);
    assert!(order("discard") < order("disable"), "the waiting pages are dropped first: {:?}", driver.log);
}

#[test]
fn a_failed_transfer_ends_it_and_returns_the_source_to_state_five_before_disabling() {
    let mut driver = Script {
        notices: [Notice::Ready].into(),
        transfers: [page(), Err("The paper jammed.".into())].into(),
        pending: [-1].into(),
        ..Script::default()
    };
    let scan = run(&mut driver, &|| false, &|_| {}).expect("the first page is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("jammed")));
    assert_eq!(driver.log[driver.log.len() - 3..], ["end", "discard", "disable"]);
}

#[test]
fn a_scan_that_ends_before_any_page_is_an_error() {
    let mut closed = Script { notices: [Notice::Close].into(), ..Script::default() };
    assert!(run(&mut closed, &|| false, &|_| {}).is_err());
    let mut silent = Script::default();
    assert!(run(&mut silent, &|| false, &|_| {}).is_err_and(|e| e.message().contains("in time")));
    let jam = ScanError::new(ErrorKind::PaperJam, "The paper jammed.");
    let mut jammed = Script { notices: [Notice::Ready].into(), transfers: [Err(jam)].into(), ..Script::default() };
    let failed = run(&mut jammed, &|| false, &|_| {});
    assert!(failed.is_err_and(|e| e.kind() == ErrorKind::PaperJam), "the caller can tell a jam from other failures");
}

#[test]
fn containers_are_read_from_their_own_header_and_a_runaway_count_is_refused() {
    let mut list = Vec::new();
    list.extend_from_slice(&TWTY_FIX32.to_le_bytes());
    list.extend_from_slice(&2u32.to_le_bytes());
    list.extend_from_slice(&[0; 8]);
    for dpi in [150.0, 300.0] {
        list.extend_from_slice(&fix32(dpi).to_le_bytes());
    }
    assert_eq!(container_len(TWON_ENUMERATION, &list), Some(list.len()));
    let parsed = parse_container(TWON_ENUMERATION, &list).expect("two resolutions");
    assert_eq!(dpi_choices(&parsed), [150, 300]);
    assert_eq!(parse_container(TWON_ENUMERATION, &list[..list.len() - 1]), None, "a short list is not read past its end");
    let mut runaway = list.clone();
    runaway[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(container_len(TWON_ENUMERATION, &runaway), None);
}

#[test]
fn a_page_becomes_a_bmp_whose_pixels_start_after_its_palette() {
    let mono = dib(9, -3, 1);
    assert_eq!(dib_len(&mono, usize::MAX), Ok(mono.len()), "a top-down page is read too");
    let file = bmp(&mono).expect("a BMP");
    assert_eq!(&file[..2], b"BM");
    let offset = u32_at(&file, 10).expect("an offset") as usize;
    assert_eq!(offset, 14 + 40 + 2 * 4, "the two palette entries come before the pixels");
    assert_eq!(file.len(), 14 + mono.len());
    assert!(dib_len(&dib(4000, 4000, 24), 1024).is_err(), "a page over the limit is refused");
    assert!(dib_len(&dib(0, 4, 24), usize::MAX).is_err());
}
