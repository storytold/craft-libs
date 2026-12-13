use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use super::*;
use crate::Paper;

/// A packed DIB of `width` by `height` pixels at `bits` per pixel, with a full palette when it has one.
fn dib(width: i32, height: i32, bits: u16) -> Vec<u8> {
    dib_filled(width, height, bits, 0x5a)
}

/// A DIB whose palette and pixels are all `fill`, so pages can be told apart.
fn dib_filled(width: i32, height: i32, bits: u16, fill: u8) -> Vec<u8> {
    let palette = if bits <= 8 { 1usize << bits } else { 0 };
    let row = (width as usize * usize::from(bits)).div_ceil(32) * 4;
    let mut out = Vec::new();
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    out.resize(40 + palette * 4 + row * height.unsigned_abs() as usize, fill);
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

#[test]
fn a_feeder_scan_turns_on_automatic_feeding_and_a_glass_scan_leaves_it() {
    let mut feeder = sheet_feeder();
    feeder.values.insert(CAP_AUTOFEED, Container::One(0));
    configure(&mut feeder, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).expect("a feeder scan");
    assert_eq!(feeder.values.get(&CAP_AUTOFEED), Some(&Container::One(1)), "the stack moves along between pages");
    // A Source without the setting still scans its feeder.
    let mut plain = sheet_feeder();
    plain.accepts = |cap, value| match cap {
        CAP_AUTOFEED | CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    assert!(configure(&mut plain, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).is_ok());
    // A glass scan does not touch it.
    let mut desk = sheet_feeder();
    desk.accepts = |cap, _| (cap != CAP_DUPLEXENABLED).then_some(true);
    configure(&mut desk, Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter)).expect("a glass scan");
    assert_eq!(desk.values.get(&CAP_AUTOFEED), None);
}

#[test]
fn a_driver_that_keeps_straightening_on_after_being_asked_not_to_says_so() {
    let as_fed = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter).with_straightening(false);
    // The driver remembers deskew on from an earlier session and refuses to turn it off.
    let mut stubborn = sheet_feeder();
    stubborn.values.insert(ICAP_AUTOMATICDESKEW, Container::One(1));
    stubborn.accepts = |cap, value| match cap {
        ICAP_AUTOMATICDESKEW | CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        _ => Some(true),
    };
    assert_eq!(configure(&mut stubborn, as_fed).ok(), Some(Deskew::StillOn), "pages may be straightened after all");
    // A driver without deskew keeps the usual answer.
    let mut plain = sheet_feeder();
    plain.accepts = stubborn.accepts;
    assert_eq!(configure(&mut plain, as_fed).ok(), Some(Deskew::NotAsked));
}

#[test]
fn a_glass_scan_whose_feeder_stays_on_is_refused_and_one_without_a_feeder_is_not() {
    let glass = Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter);
    // The driver fails to switch its feeder off and the feeder stays on: pages would come from the feeder.
    let mut stuck = sheet_feeder();
    stuck.accepts = |cap, _| match cap {
        CAP_FEEDERENABLED | CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    let refused = configure(&mut stuck, glass);
    assert!(refused.is_err_and(|e| e.message().contains("glass")), "a glass scan must not take pages from the feeder");
    // A flatbed has no feeder setting at all: nothing to switch off.
    let mut flatbed = sheet_feeder();
    flatbed.values.remove(&CAP_FEEDERENABLED);
    flatbed.accepts = |cap, _| match cap {
        CAP_FEEDERENABLED | CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    assert!(configure(&mut flatbed, glass).is_ok());
    // The driver reports an error but the feeder reads off: the glass is selected.
    let mut grumpy = sheet_feeder();
    grumpy.values.insert(CAP_FEEDERENABLED, Container::One(0));
    grumpy.accepts = stuck.accepts;
    assert!(configure(&mut grumpy, glass).is_ok());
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
fn a_resolution_the_driver_changes_while_setting_the_other_axis_is_refused() {
    // Setting Y moves X to 150 dpi, as a driver that ties its axes together may.
    let mut drifting = checking(|values, cap, _| {
        if cap == ICAP_YRESOLUTION {
            values.insert(ICAP_XRESOLUTION, Container::One(fix32(150.0)));
        }
    });
    let refused = configure(&mut drifting, feeder_scan());
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("150")), "the scan would run at 150 by 200 dpi");
    // A driver that keeps both axes together at the requested value scans.
    let mut tied = checking(|values, cap, value| {
        if cap == ICAP_YRESOLUTION {
            values.insert(ICAP_XRESOLUTION, Container::One(value));
        }
    });
    assert!(configure(&mut tied, feeder_scan()).is_ok());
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
fn the_device_stays_taken_until_the_twain_source_has_closed() {
    /// Stands for the session: on closing, it records whether another job could take the device now.
    struct Closing<'a> {
        key: String,
        free_while_closing: &'a std::cell::Cell<Option<bool>>,
    }
    impl Drop for Closing<'_> {
        fn drop(&mut self) {
            let next = guard::lease(&self.key);
            self.free_while_closing.set(Some(next.is_ok()));
            if let Ok(lease) = next {
                lease.finished(true);
            }
        }
    }
    let key = format!("twain-test-{}", line!());
    let seen = std::cell::Cell::new(None);
    let mut held = Held { session: Closing { key: key.clone(), free_while_closing: &seen }, lease: guard::lease(&key).unwrap() };
    held.lease.outcome(true);
    drop(held);
    assert_eq!(seen.get(), Some(false), "another route must not take the device while the Source closes");
    let after = guard::lease(&key);
    assert!(after.is_ok(), "once closed, a clean job leaves the device free");
    if let Ok(lease) = after {
        lease.finished(true);
    }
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
    /// The Source refuses MSG_DISABLEDS.
    refuses_disable: bool,
    /// The Source shows its own window when enabled.
    shows_window: bool,
    /// What the person changes in that window, as capability values a [`Desk`] takes on when enabled; `u32::MAX`
    /// makes the capability unreadable.
    window: Vec<(u16, u32)>,
}

/// [`super::run`] for a driver whose settings need no reading back.
fn run(d: &mut impl Driver, cancelled: &dyn Fn() -> bool, report: &dyn Fn(ScanEvent)) -> Result<TwainScan, ScanError> {
    super::run(d, cancelled, report, &mut |_| Ok(()))
}

impl Driver for Script {
    fn enable(&mut self) -> Result<bool, ScanError> {
        self.log.push("enable");
        Ok(self.shows_window)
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
    fn discard(&mut self) -> Result<(), ScanError> {
        self.log.push("discard");
        Ok(())
    }
    fn disable(&mut self) -> Result<(), ScanError> {
        self.log.push("disable");
        if self.refuses_disable {
            return Err("The TWAIN driver reported a failure.".into());
        }
        Ok(())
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
        for (cap, value) in std::mem::take(&mut self.script.window) {
            match value {
                u32::MAX => self.caps.values.remove(&cap),
                value => self.caps.values.insert(cap, Container::One(value)),
            };
        }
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
    fn discard(&mut self) -> Result<(), ScanError> {
        self.script.discard()
    }
    fn disable(&mut self) -> Result<(), ScanError> {
        self.script.disable()
    }
}

#[test]
fn a_cancel_at_the_scanner_stops_the_pages_and_keeps_those_received() {
    // A page, then the user cancels at the scanner, with more sheets still pending.
    let mut script = Script {
        transfers: [page(), Ok(Transfer::Cancelled), page()].into(),
        pending: [2, 1].into(),
        notices: [Notice::Ready].into(),
        ..Script::default()
    };
    let scan = run(&mut script, &|| false, &|_| {}).expect("the page received is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("cancelled")));
    assert_eq!(script.log.iter().filter(|s| **s == "transfer").count(), 2, "no page is asked for after the cancel: {:?}", script.log);
    assert!(script.log.ends_with(&["end", "discard", "disable"]), "the remaining sheets are dropped: {:?}", script.log);
    // A cancel before any page is the scan's error.
    let mut first =
        Script { transfers: [Ok(Transfer::Cancelled), page()].into(), pending: [1].into(), notices: [Notice::Ready].into(), ..Script::default() };
    assert_eq!(run(&mut first, &|| false, &|_| {}).err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
}

#[test]
fn a_source_that_will_not_disable_gets_no_glass_scan_and_keeps_its_pages() {
    let desk = |transfers: Vec<Result<Transfer, ScanError>>| {
        let mut caps = sheet_feeder();
        // This scanner can turn its feeder off and scan the glass.
        caps.accepts = |cap, value| match cap {
            ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
            _ => Some(true),
        };
        let script =
            Script { notices: [Notice::Ready, Notice::Ready].into(), transfers: transfers.into(), refuses_disable: true, ..Script::default() };
        Desk { caps, script }
    };
    let auto = Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter);
    // The feeder proves empty, but the Source is still enabled: the glass must not be configured on it.
    let mut stuck = desk(vec![Err(ScanError::new(ErrorKind::FeederEmpty, "The feeder is empty."))]);
    let error = scan_with(&mut stuck, auto, &|| false, &|_| {}).err().expect("no glass scan");
    assert_ne!(error.kind(), ErrorKind::FeederEmpty, "{error}");
    assert_eq!(stuck.script.log.iter().filter(|s| **s == "enable").count(), 1, "one scan only");
    // A page already received is kept, with the failure said.
    let mut kept = desk(vec![page()]);
    let scan = scan_with(&mut kept, auto, &|| false, &|_| {}).expect("the page is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("did not end the scan")));
}

#[test]
fn only_a_failed_or_partial_scan_makes_the_device_rest_not_the_driver_window_notice() {
    let script = |transfers: Vec<Result<Transfer, ScanError>>, pending: Vec<i16>| Script {
        notices: [Notice::Ready].into(),
        transfers: transfers.into(),
        pending: pending.into(),
        shows_window: true,
        ..Script::default()
    };
    // Every page arrived and the Source disabled; the driver's window is still said.
    let whole = run(&mut script(vec![page()], vec![0]), &|| false, &|_| {});
    assert!(whole.as_ref().is_ok_and(|scan| scan.warning.as_deref().is_some_and(|w| w.contains("own window"))));
    assert!(clean(&whole), "the window notice alone is not a failed job");
    // A page lost, a cancel at the scanner, and a Source that will not disable all rest the device.
    let unreadable = Ok(Transfer::Page { dib: vec![0; 8], dpi: 200.0 });
    assert!(!clean(&run(&mut script(vec![page(), unreadable], vec![1, 0]), &|| false, &|_| {})));
    assert!(!clean(&run(&mut script(vec![page(), Ok(Transfer::Cancelled)], vec![1, 0]), &|| false, &|_| {})));
    let mut stuck = script(vec![page()], vec![0]);
    stuck.refuses_disable = true;
    assert!(!clean(&run(&mut stuck, &|| false, &|_| {})));
}

#[test]
fn a_driver_window_that_changes_the_source_names_the_pages_by_what_the_driver_used() {
    let desk = |window: Vec<(u16, u32)>| {
        let mut caps = sheet_feeder();
        // This scanner can turn its feeder off and scan the glass, and scan both sides.
        caps.accepts = |cap, value| match cap {
            ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
            _ => Some(true),
        };
        let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), shows_window: true, window, ..Script::default() };
        Desk { caps, script }
    };
    let at = |source| Settings::new(source, 200, Colour::Gray, Paper::Letter);
    // A feeder job the person turned to the glass, straightening off.
    let mut turned = desk(vec![(CAP_FEEDERENABLED, 0), (ICAP_AUTOMATICDESKEW, 0)]);
    let scan = scan_with(&mut turned, at(Source::Feeder), &|| false, &|_| {}).expect("one page");
    assert_eq!((scan.source, scan.deskew), (Source::Glass, Deskew::NotAsked));
    assert!(scan.warning.is_some_and(|w| w.contains("own window")), "the window is still said");
    // A glass job the person turned to both sides of the feeder: its straightening, off for the glass, stays off.
    let mut both = desk(vec![(CAP_FEEDERENABLED, 1), (CAP_DUPLEXENABLED, 1)]);
    let scan = scan_with(&mut both, at(Source::Glass), &|| false, &|_| {}).expect("one page");
    assert_eq!((scan.source, scan.deskew), (Source::Duplex, Deskew::Unavailable));
    // A feeder job whose driver no longer says which source it uses: no page is taken under a guessed name.
    let mut silent = desk(vec![(CAP_FEEDERENABLED, u32::MAX)]);
    let refused = scan_with(&mut silent, at(Source::Feeder), &|| false, &|_| {}).err().expect("the pages cannot be named");
    assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    assert!(!silent.script.log.contains(&"transfer") && silent.script.log.contains(&"discard"), "{:?}", silent.script.log);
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
    let (first, second) = (dib_filled(4, 2, 24, 0x11), dib_filled(4, 2, 24, 0x22));
    let transfers = [&first, &second].map(|dib| Ok(Transfer::Page { dib: dib.clone(), dpi: 200.0 }));
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: transfers.into(), pending: [-1, 0].into(), ..Script::default() };
    let events = RefCell::new(Vec::new());
    let scan = run(&mut driver, &|| false, &|e| events.borrow_mut().push(e)).expect("two pages");
    assert_eq!(scan.files.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["page-0001.bmp", "page-0002.bmp"]);
    // Each file holds its own page's image, in the order the driver sent them.
    assert!(scan.files[0].1.ends_with(&first) && scan.files[1].1.ends_with(&second), "the pages' images are out of order");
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
    // Both calls must happen: a missing one would compare as `None`, which sorts first.
    let order = |step| driver.log.iter().position(|s| *s == step).unwrap_or_else(|| panic!("no {step}: {:?}", driver.log));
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
