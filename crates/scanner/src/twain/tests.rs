use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use craft_testkit::hostile::{HammerConfig, hammer};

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

/// A driver whose capabilities are a table: a missing entry is unsupported (TWCC_CAPUNSUPPORTED), a setting is taken
/// when `accepts` says so, and reading a capability in `unreadable` fails.
struct Caps {
    values: HashMap<u16, Container>,
    accepts: fn(u16, u32) -> Option<bool>,
    area: (f64, f64),
    requested: Option<(f64, f64)>,
    /// Where the driver puts the frame's top left corner, whatever was asked.
    origin: (f64, f64),
    unreadable: Vec<u16>,
}

fn unsupported() -> ScanError {
    condition(ffi::TWRC_FAILURE, Some(13))
}

impl Negotiate for Caps {
    fn get(&mut self, cap: u16, current: bool) -> Result<Container, ScanError> {
        if self.unreadable.contains(&cap) {
            return Err("The TWAIN driver reported an error.".into());
        }
        let all = self.values.get(&cap).cloned().ok_or_else(unsupported)?;
        Ok(match all {
            // A range's current value is its lowest until one is set.
            Container::Range { min, .. } if current => Container::One(min),
            all => all,
        })
    }
    fn set(&mut self, cap: u16, _item_type: u16, value: u32) -> Result<bool, ScanError> {
        let taken = (self.accepts)(cap, value).ok_or_else(unsupported)?;
        if taken {
            self.values.insert(cap, Container::One(value));
        }
        Ok(taken)
    }
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError> {
        let (left, top) = self.origin;
        self.requested = Some((width, height));
        Ok(Edges { left, top, right: left + width.min(self.area.0), bottom: top + height.min(self.area.1) })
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
    Caps { values, accepts, requested: None, area: (8.5, 14.0), origin: (0.0, 0.0), unreadable: Vec::new() }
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
fn two_sided_scans_are_offered_only_by_a_feeder_with_a_duplex_unit_that_takes_them() {
    let takes: fn(u16, u32) -> Option<bool> = |cap, value| Some(cap != CAP_FEEDERENABLED || value == 1);
    let refuses: fn(u16, u32) -> Option<bool> = |cap, value| match cap {
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => (value == 0).then_some(true),
        _ => Some(true),
    };
    // CAP_DUPLEX is 0 for no duplex unit, 1 for one that scans both sides in one pass and 2 for one that takes two.
    for (unit, accepts, offered) in [(1, takes, true), (2, takes, true), (0, takes, false), (1, refuses, false)] {
        let mut driver = sheet_feeder();
        driver.values.insert(CAP_DUPLEX, Container::One(unit));
        driver.accepts = accepts;
        let sources = Capabilities { model: "feeder".into(), profiles: probe(&mut driver) }.sources();
        assert!(sources.contains(&Source::Feeder), "{sources:?}");
        assert_eq!(sources.contains(&Source::Duplex), offered, "duplex unit {unit}: {sources:?}");
    }
}

#[test]
fn a_range_of_resolutions_is_offered_whole_whatever_its_step() {
    let range = |min, max, step| Container::Range { min: fix32(min), max: fix32(max), step: fix32(step) };
    // Every 100 dpi; steps of 2.5, whose whole resolutions lie 2 and 3 apart; one value alone; and axes that share some.
    for (x, y) in [
        (range(100.0, 600.0, 100.0), range(100.0, 600.0, 100.0)),
        (range(100.0, 130.0, 2.5), range(100.0, 130.0, 2.5)),
        (range(300.0, 300.0, 1.0), range(300.0, 300.0, 1.0)),
        (range(301.0, 341.0, 4.0), range(303.0, 345.0, 6.0)),
    ] {
        let ranges = dpi_ranges(&x, &y);
        let mut profile = probe(&mut sheet_feeder()).remove(0);
        (profile.resolutions, profile.ranges) = (vec![].into(), ranges.into());
        let caps = Capabilities { model: "feeder".into(), profiles: vec![profile.clone()] };
        for dpi in 1..=700 {
            let settings = Settings::new(profile.mode, dpi, profile.colours[0], Paper::Letter);
            assert_eq!(caps.supports(settings), accepts(&x, dpi) && accepts(&y, dpi), "{dpi} dpi of {x:?} and {y:?}");
        }
    }
}

#[test]
fn a_damaged_or_open_ended_range_offers_only_what_lies_between_its_ends() {
    let range = |min, max, step| Container::Range { min: fix32(min), max: fix32(max), step: fix32(step) };
    // No step: every value from one end to the other.
    let any = range(100.0, 600.0, 0.0);
    assert!([100, 333, 600].iter().all(|&dpi| accepts(&any, dpi)));
    assert!([99, 601].iter().all(|&dpi| !accepts(&any, dpi)));
    // Ends the wrong way round hold nothing, and 0 is no resolution.
    assert!(dpi_choices(&range(600.0, 100.0, 0.0)).is_empty());
    assert_eq!(dpi_choices(&Container::List(vec![0, fix32(300.0)])), [300]);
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
    // A frame of the asked size that the driver moved off the top left would lose the page's left or top edge.
    for origin in [(0.5, 0.0), (0.0, 0.5)] {
        let mut driver = sheet_feeder();
        driver.origin = origin;
        let moved = configure(&mut driver, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter));
        assert!(moved.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "a frame moved to {origin:?}");
    }
    // It keeps to files (1), whose pages this would not find in memory.
    let mut driver = sheet_feeder();
    driver.values.insert(ICAP_XFERMECH, Container::One(1));
    driver.accepts = |cap, _| (cap != CAP_DUPLEXENABLED).then_some(cap != ICAP_XFERMECH);
    let filed = configure(&mut driver, feeder_scan());
    assert!(filed.is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("transfer")));
    let mut driver = sheet_feeder();
    driver.values.extend([(CAP_PAPERDETECTABLE, Container::One(1)), (CAP_FEEDERLOADED, Container::One(0))]);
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
fn a_glass_scan_waits_while_a_feeder_that_detects_paper_holds_some() {
    let glass = Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter);
    // Only a feeder that can detect paper and reports some keeps the glass from scanning.
    for (detectable, loaded, refused) in [(Some(1), 1, true), (Some(1), 0, false), (Some(0), 1, false), (None, 1, false)] {
        let mut desk = sheet_feeder();
        desk.accepts = |cap, value| match cap {
            CAP_DUPLEXENABLED => None,
            ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
            _ => Some(true),
        };
        desk.values.insert(CAP_FEEDERLOADED, Container::One(loaded));
        if let Some(detectable) = detectable {
            desk.values.insert(CAP_PAPERDETECTABLE, Container::One(detectable));
        }
        let result = configure(&mut desk, glass);
        if refused {
            assert!(result.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "detectable {detectable:?}, loaded {loaded}");
        } else {
            assert!(result.is_ok(), "detectable {detectable:?}, loaded {loaded}: {:?}", result.err());
        }
    }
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
    // A Source that has the setting, reads it off and will not turn it on cannot move its stack along.
    let mut manual = sheet_feeder();
    manual.values.insert(CAP_AUTOFEED, Container::One(0));
    manual.accepts = |cap, value| match cap {
        CAP_AUTOFEED => Some(false),
        CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        _ => Some(true),
    };
    let refused = configure(&mut manual, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter));
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "the feeder would stop after one page");
    // Nor is its feeder offered, so the mode cannot be chosen at all.
    manual.values.insert(CAP_FEEDERENABLED, Container::One(0));
    let offered = probe(&mut manual);
    assert!(offered.iter().any(|p| p.mode == Source::Glass));
    assert!(offered.iter().all(|p| p.mode == Source::Glass), "a feeder that cannot feed was offered");
    manual.unreadable.push(CAP_AUTOFEED);
    assert!(
        configure(&mut manual, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter))
            .is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("reported an error"))
    );
    assert!(probe(&mut manual).iter().all(|p| p.mode == Source::Glass), "a feeder that may not feed was offered");
    // A glass scan does not touch it.
    let mut desk = sheet_feeder();
    desk.accepts = |cap, _| (cap != CAP_DUPLEXENABLED).then_some(true);
    configure(&mut desk, Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter)).expect("a glass scan");
    assert_eq!(desk.values.get(&CAP_AUTOFEED), None);
}

#[test]
fn a_scan_turns_the_drivers_progress_window_off_and_runs_without_that_setting() {
    let feeder = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter);
    let mut driver = sheet_feeder();
    configure(&mut driver, feeder).expect("a feeder scan");
    assert_eq!(driver.values.get(&CAP_INDICATORS), Some(&Container::One(0)), "the driver's progress window was left on");
    // A driver that has no such setting still scans.
    let mut plain = sheet_feeder();
    plain.accepts = |cap, value| match cap {
        CAP_INDICATORS | CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    assert!(configure(&mut plain, feeder).is_ok(), "a driver without the setting was refused");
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
fn a_driver_that_would_choose_the_source_or_the_colour_itself_is_told_not_to() {
    let choosing = |accepts: fn(u16, u32) -> Option<bool>, more: &[(u16, u32)]| {
        // The driver remembers both settings on from an earlier session.
        let mut driver = sheet_feeder();
        let on = [(CAP_AUTOMATICSENSEMEDIUM, 1), (ICAP_AUTOMATICCOLORENABLED, 1)];
        driver.values.extend(on.iter().chain(more).map(|&(cap, value)| (cap, Container::One(value))));
        driver.accepts = accepts;
        driver
    };
    let mut willing = choosing(sheet_feeder().accepts, &[]);
    configure(&mut willing, feeder_scan()).expect("a feeder scan");
    for cap in [CAP_AUTOMATICSENSEMEDIUM, ICAP_AUTOMATICCOLORENABLED] {
        assert_eq!(willing.values.get(&cap), Some(&Container::One(0)), "{cap:#x} was left on");
    }
    // One that keeps choosing the colour may send another than the one asked for.
    let mut coloured = choosing(|cap, _| (!matches!(cap, CAP_DUPLEXENABLED | ICAP_AUTOMATICCOLORENABLED)).then_some(true), &[]);
    assert_eq!(configure(&mut coloured, feeder_scan()).map_err(|e| e.kind()), Err(ErrorKind::Unsupported));
    // One that keeps choosing the source takes the feeder only while it holds paper, so it must say that it does, and
    // that it can tell.
    let sensing: fn(u16, u32) -> Option<bool> = |cap, _| (!matches!(cap, CAP_DUPLEXENABLED | CAP_AUTOMATICSENSEMEDIUM)).then_some(true);
    for says in [&[][..], &[(CAP_PAPERDETECTABLE, 1)], &[(CAP_FEEDERLOADED, 1)]] {
        let mut silent = choosing(sensing, says);
        assert_eq!(configure(&mut silent, feeder_scan()).map_err(|e| e.kind()), Err(ErrorKind::Unsupported), "{says:?}");
    }
    let mut loaded = choosing(sensing, &[(CAP_PAPERDETECTABLE, 1), (CAP_FEEDERLOADED, 1)]);
    assert!(configure(&mut loaded, feeder_scan()).is_ok(), "the driver takes the feeder that was chosen");
    // One that refuses and then fails to read the setting may be choosing. One that took the request is not.
    for (cap, refusing) in [(CAP_AUTOMATICSENSEMEDIUM, sensing), (ICAP_AUTOMATICCOLORENABLED, coloured.accepts)] {
        for (accepts, offered) in [(refusing, false), (sheet_feeder().accepts, true)] {
            let mut unread = choosing(accepts, &[]);
            unread.unreadable.push(cap);
            let answer = configure(&mut unread, feeder_scan());
            assert_eq!(answer.is_ok(), offered, "{cap:#x}: {:?}", answer.err());
        }
    }
    // While it chooses, the driver gives its feeder's length for the glass, whose own is 11 inches.
    let caps = choosing(|cap, _| (cap != CAP_DUPLEXENABLED).then_some(true), &[]);
    let mut desk = Ruled {
        caps,
        rule: |values, cap, _| {
            if cap == CAP_AUTOMATICSENSEMEDIUM {
                values.insert(ICAP_PHYSICALHEIGHT, Container::One(fix32(11.0)));
            }
        },
    };
    let offered = probe(&mut desk);
    let glass = offered.iter().find(|p| p.mode == Source::Glass).expect("the glass is offered");
    assert_eq!(glass.max, nominal((8.5, 11.0)), "the feeder's length was offered for the glass");
}

#[test]
fn a_driver_that_does_not_measure_in_inches_is_offered_for_no_scan() {
    // It keeps to centimetres (1): its sizes and resolutions would be taken for inches, and every scan refused.
    let mut metric = sheet_feeder();
    metric.values.insert(ICAP_UNITS, Container::One(1));
    metric.accepts = |cap, value| match cap {
        ICAP_UNITS => Some(false),
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    assert!(configure(&mut metric, feeder_scan()).is_err());
    assert_eq!(probe(&mut metric).len(), 0, "a scan that is always refused was offered");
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
    assert!(probe(&mut grumpy).iter().any(|p| p.mode == Source::Glass));
    grumpy.unreadable.push(CAP_FEEDERENABLED);
    assert!(!probe(&mut grumpy).iter().any(|p| p.mode == Source::Glass));
}

/// The source and straightening the driver reports once a page is ready.
fn effective_settings(d: &mut impl Negotiate, asked: Settings) -> Result<(Source, Deskew), ScanError> {
    let source = effective_source(d, asked)?;
    Ok((source, effective_deskew(d, asked, source)?))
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
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError> {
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
    // Setting the frame moves X to 150 dpi after both axes were read back: the final readback refuses it.
    let mut framed = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(ICAP_XRESOLUTION, Container::One(fix32(150.0)));
        }
    });
    let refused = configure(&mut framed, feeder_scan());
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("150")), "the frame moved the resolution");
}

#[test]
fn a_source_or_colour_the_driver_moves_with_a_later_setting_is_refused() {
    // Setting the frame turns the feeder off, or the colour mode to colour, after the driver took each as asked.
    let mut unfed = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(CAP_FEEDERENABLED, Container::One(0));
        }
    });
    let mut recoloured = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(ICAP_PIXELTYPE, Container::One(pixel_type(Colour::Colour)));
        }
    });
    // Or it goes back to one page, or stops feeding the stack along.
    let mut one_page = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(CAP_XFERCOUNT, Container::One(1));
        }
    });
    let mut hand_fed = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(CAP_AUTOFEED, Container::One(0));
        }
    });
    for driver in [&mut unfed, &mut recoloured, &mut one_page, &mut hand_fed] {
        let refused = configure(driver, feeder_scan());
        assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "the scan would not run as chosen");
    }
}

#[test]
fn deskew_the_driver_turns_on_once_the_frame_is_set_counts_though_the_first_request_read_off() {
    // The driver keeps deskew off while it is asked, then turns it on for the scan frame.
    let mut late = checking(|values, cap, _| {
        if cap == FRAME {
            values.insert(ICAP_AUTOMATICDESKEW, Container::One(1));
        }
    });
    assert_eq!(configure(&mut late, feeder_scan()).ok(), Some(Deskew::Accepted));
    // One that never turns it on stays unable to straighten.
    let mut never = checking(|_, _, _| {});
    assert_eq!(configure(&mut never, feeder_scan()).ok(), Some(Deskew::Unavailable));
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

/// A driver that fails every capability call with this condition.
struct Answers(u16);

impl Negotiate for Answers {
    fn get(&mut self, _: u16, _: bool) -> Result<Container, ScanError> {
        Err(condition(ffi::TWRC_FAILURE, Some(self.0)))
    }
    fn set(&mut self, _: u16, _: u16, _: u32) -> Result<bool, ScanError> {
        Err(condition(ffi::TWRC_FAILURE, Some(self.0)))
    }
    fn set_area(&mut self, _: f64, _: f64) -> Result<Edges, ScanError> {
        Err(condition(ffi::TWRC_FAILURE, Some(self.0)))
    }
}

#[test]
fn a_scanner_that_is_turned_off_is_not_taken_for_one_that_offers_nothing() {
    // TWCC_CHECKDEVICEONLINE to every question: the person is told to turn the scanner on.
    assert_eq!(offered(&mut Answers(23)).err().map(|e| e.kind()), Some(ErrorKind::Offline));
    // A driver that has none of the settings, or gives no reason (TWCC_BUMMER), names no fault of the scanner's.
    for code in [13, 1] {
        assert_eq!(offered(&mut Answers(code)).map(|profiles| profiles.len()), Ok(0), "condition {code}");
    }
}

#[test]
fn a_capability_the_driver_cannot_read_now_is_not_taken_as_absent() {
    let glass = Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter);
    // TWCC_CAPSEQERROR and TWCC_CAPBADOPERATION: the driver's window may have turned to the feeder, and it will not say.
    for code in [14, 15] {
        assert!(effective_settings(&mut Answers(code), glass).is_err(), "condition {code} named the pages as the glass's");
        assert!(!one_sided(&mut Answers(code)), "condition {code} confirmed a one-sided scan");
    }
    // TWCC_CAPUNSUPPORTED: a flatbed with no feeder setting.
    assert_eq!(effective_settings(&mut Answers(13), glass).ok().map(|(source, _)| source), Some(Source::Glass));
    assert!(one_sided(&mut Answers(13)));
}

#[test]
fn the_device_stays_taken_until_the_twain_source_has_closed() {
    /// Stands for the session: on closing, it records whether another job could take the device now.
    struct Closing<'a> {
        key: String,
        free_while_closing: &'a std::cell::Cell<Option<bool>>,
    }
    impl Close for Closing<'_> {
        fn close(&mut self) -> Result<(), ScanError> {
            Ok(())
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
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
    let (_dir, marker) = marker();
    let mut held = Held {
        session: Closing { key: key.clone(), free_while_closing: &seen },
        marker: marker.begin(&DriverLoad::Listing).unwrap(),
        lease: guard::lease(&key).unwrap(),
        handle: None,
    };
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
fn a_source_that_does_not_close_keeps_its_pages_but_makes_the_device_rest() {
    /// Stands for a session whose Source or manager refuses to close.
    struct Stuck;
    impl Close for Stuck {
        fn close(&mut self) -> Result<(), ScanError> {
            Err("TWRC_FAILURE".into())
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
    }
    let key = format!("twain-test-{}", line!());
    let scan = TwainScan {
        files: vec![("page-1.bmp".into(), vec![1, 2, 3])],
        warning: None,
        dpi: 200.0,
        page_dpi: vec![(200.0, 200.0)],
        deskew: Deskew::NotAsked,
        source: Source::Glass,
        stop: None,
        failure: None,
        own_window: false,
        stopping: false,
        check: None,
    };
    let (_dir, marker) = marker();
    let held = Held { session: Stuck, marker: marker.begin(&DriverLoad::Listing).unwrap(), lease: guard::lease(&key).unwrap(), handle: None };
    let ended = held.run(|_| Ok(scan)).expect("the pages are kept");
    assert_eq!(ended.files.len(), 1);
    assert!(ended.warning.is_some_and(|w| w.contains("close")), "the caller is told the driver did not close");
    let next = guard::lease(&key);
    assert!(next.as_ref().is_err_and(|e| e.kind() == ErrorKind::Resting), "the device rests after a teardown that failed");
}

#[test]
fn a_scan_that_unwinds_asks_for_a_check_and_keeps_the_marker_of_a_source_that_does_not_close() {
    /// Stands for a session that closes, or whose Source or manager refuses to.
    struct Closes(bool);
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            if self.0 { Ok(()) } else { Err("TWRC_FAILURE".into()) }
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
    }
    for closes in [false, true] {
        let key = format!("twain-test-{}-{closes}", line!());
        let (_dir, marker) = marker();
        let held =
            Held { session: Closes(closes), marker: marker.begin(&DriverLoad::Listing).unwrap(), lease: guard::lease(&key).unwrap(), handle: None };
        // The scan's thread unwinds while it holds the session, before `run` has ended the job.
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _held = held;
            std::panic::resume_unwind(Box::new("the scan unwinds"));
        }));
        assert!(unwound.is_err());
        let asks = marker.begin(&DriverLoad::Listing).err().map(|e| e.kind());
        assert_eq!(asks, (!closes).then_some(ErrorKind::ConfirmReload), "closes {closes}: whether the next load asks first");
        let refused = guard::lease(&key).err().expect("the device takes no job yet");
        assert!(refused.check_before_retry().is_some(), "closes {closes}: no check that the scanner is idle: {refused}");
    }
}

#[test]
fn a_scan_that_panics_is_an_error_naming_the_check_its_device_needs() {
    /// Stands for a session whose Source was asked to enable or not, and which closes or refuses to.
    struct Closes {
        enabled: bool,
        closes: bool,
    }
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            if self.closes { Ok(()) } else { Err("TWRC_FAILURE".into()) }
        }
        fn asked_to_enable(&self) -> bool {
            self.enabled
        }
    }
    // Only a panic before the job started, with the driver closed after it, leaves nothing to check.
    for (enabled, closes, checks) in [(true, true, true), (true, false, true), (false, false, true), (false, true, false)] {
        let key = format!("twain-test-{}-{enabled}-{closes}", line!());
        let (_dir, marker) = marker();
        let held = Held {
            session: Closes { enabled, closes },
            marker: marker.begin(&DriverLoad::Listing).unwrap(),
            lease: guard::lease(&key).unwrap().before_sending(),
            handle: None,
        };
        let error = held.run(|_| std::panic::resume_unwind(Box::new("the scan panics"))).err().expect("no scan");
        assert_eq!(error.check_before_retry().is_some(), checks, "enabled {enabled}, closes {closes}: {error}");
        assert_eq!(marker.left_over().unwrap().is_some(), !closes, "enabled {enabled}, closes {closes}: the marker");
        let next = guard::lease(&key).map(guard::Lease::unused);
        assert_eq!(next.is_err(), checks, "enabled {enabled}, closes {closes}: the next job");
        // The refusal asks for the same check as the scan's error, so one answer clears it.
        assert_eq!(next.err().as_ref().and_then(ScanError::check_before_retry), error.check_before_retry(), "enabled {enabled}, closes {closes}");
    }
}

#[test]
fn a_setting_the_driver_refuses_before_the_source_is_enabled_starts_no_rest() {
    /// Stands for a session that closes as asked, with the Source asked to enable or not, or failing to close.
    struct Closes {
        enabled: bool,
        closes: bool,
    }
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            if self.closes { Ok(()) } else { Err("TWRC_FAILURE".into()) }
        }
        fn asked_to_enable(&self) -> bool {
            self.enabled
        }
    }
    let rests = |enabled: bool, closes: bool| {
        let key = format!("twain-test-{}-{enabled}-{closes}", line!());
        let (_dir, marker) = marker();
        let held = Held {
            session: Closes { enabled, closes },
            marker: marker.begin(&DriverLoad::Listing).unwrap(),
            lease: guard::lease(&key).unwrap().before_sending(),
            handle: None,
        };
        let result = held.run(|_| Err(ScanError::new(ErrorKind::Unsupported, "The TWAIN driver refused the setting.")));
        assert!(
            result.is_err_and(|e| e.kind() == ErrorKind::Unsupported && e.message().contains("refused") && e.message().contains("close") != closes)
        );
        let next = guard::lease(&key);
        let resting = next.as_ref().is_err_and(|e| e.kind() == ErrorKind::Resting);
        if let Ok(lease) = next {
            lease.finished(true);
        }
        resting
    };
    assert!(!rests(false, true), "a refusal before any acquisition made the device rest");
    assert!(rests(true, true), "a failed job the Source was asked to start did not make the device rest");
    assert!(rests(false, false), "a session that did not close did not make the device rest");
}

#[test]
fn a_refusal_that_never_reaches_the_scanner_does_not_make_it_rest() {
    let _slot = slot_tests();
    let capabilities = Capabilities { model: "feeder".into(), profiles: probe(&mut sheet_feeder()) };
    let (_dir, marker) = marker();
    let scanner = TwainScanner { name: "feeder".into(), maker: String::new(), key: format!("twain-test-{}", line!()), capabilities, marker };
    let job = scanner.prepare(Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).expect("the driver offers it");
    // Another TWAIN scan in this process holds the manager.
    let other = SESSION.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let refused = job.acquire(|| false, |_| {});
    let unread = TwainScanner::open(&scanner.name, &scanner.marker);
    drop(other);
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy));
    assert_eq!(unread.err().map(|e| e.kind()), Some(ErrorKind::Busy), "a driver was read beside the scan");
    let next = guard::lease(&scanner.key);
    assert!(next.is_ok(), "the scanner was never contacted, so it takes the next job at once: {:?}", next.as_ref().err());
    if let Ok(lease) = next {
        lease.finished(true);
    }
}

#[test]
fn a_device_that_takes_no_job_now_is_refused_before_the_manager_loads() {
    let _slot = slot_tests();
    let capabilities = Capabilities { model: "feeder".into(), profiles: probe(&mut sheet_feeder()) };
    let (_dir, marker) = marker();
    let (name, device) = (format!("test-{}", line!()), format!("twain-test-{}", line!()));
    let keys = [format!("twain:{name}"), device];
    let scanner = TwainScanner { key: keys[0].clone(), name, maker: String::new(), capabilities, marker }.with_device_id(&keys[1]);
    let loads = MANAGER_LOADS.load(Ordering::Relaxed);
    for taken in &keys {
        // A job by another route has the driver, or the device it was given.
        let other = guard::lease(taken).unwrap();
        let job = scanner.prepare(feeder_scan()).expect("the driver offers it");
        assert_eq!(job.acquire(|| false, |_| {}).err().map(|e| e.kind()), Some(ErrorKind::Busy), "{taken}");
        other.finished(true);
        // The refused job holds neither.
        for key in &keys {
            guard::lease(key).unwrap_or_else(|e| panic!("{key} takes no job: {e}")).finished(true);
        }
    }
    assert_eq!(MANAGER_LOADS.load(Ordering::Relaxed), loads, "the manager was loaded for a job the device refused");
}

#[test]
fn a_job_under_a_device_id_holds_the_drivers_own_lease_too() {
    /// Stands for a session that closes, after a stop the driver confirmed or not.
    struct Closes;
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            Ok(())
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
    }
    for confirmed in [true, false] {
        let (device, driver) = (format!("twain-test-{}-{confirmed}", line!()), format!("twain:test-{}-{confirmed}", line!()));
        let (_dir, marker) = marker();
        let held = Held {
            session: Closes,
            marker: marker.begin(&DriverLoad::Listing).unwrap(),
            lease: guard::lease(&device).unwrap().before_sending(),
            handle: Some(guard::lease(&driver).unwrap().before_sending()),
        };
        let stop = if confirmed { None } else { Some(StopOutcome::Unconfirmed) };
        let scan = TwainScan {
            files: vec![],
            warning: None,
            dpi: 200.0,
            page_dpi: vec![],
            deskew: Deskew::NotAsked,
            source: Source::Glass,
            stop,
            failure: None,
            own_window: false,
            stopping: false,
            check: None,
        };
        let check = held.run(|_| Ok(scan)).expect("the scan").check;
        for key in [&device, &driver] {
            let next = guard::lease(key);
            if confirmed {
                assert!(next.is_ok(), "a clean job left {key} taken");
            } else {
                assert_eq!(next.as_ref().err().and_then(ScanError::check_before_retry), check.as_ref(), "{key} took a job unchecked");
            }
            if let Ok(lease) = next {
                lease.finished(true);
            }
        }
    }
}

#[test]
fn reading_what_a_driver_offers_is_refused_beside_a_job_on_the_driver_or_its_device() {
    let (name, device) = (format!("test-{}", line!()), format!("twain-test-{}", line!()));
    let driver = format!("twain:{name}");
    for taken in [&driver, &device] {
        let job = guard::lease(taken).unwrap();
        let refused = probe_hold(&name, Some(&device));
        assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Busy), "the driver was read beside the job on {taken}");
        job.finished(true);
    }
    // While it is read, neither key takes a job; once it has been, both do.
    let held = probe_hold(&name, Some(&device)).expect("no job has the driver or its device");
    for key in [&driver, &device] {
        assert!(guard::lease(key).is_err_and(|e| e.kind() == ErrorKind::Busy), "{key} took a job while the driver was read");
    }
    drop(held);
    for key in [&driver, &device] {
        guard::lease(key).expect("the read left the key taken").finished(true);
    }
    // A device ID that is the driver's own key is held once, not refused as a second hold of itself.
    assert!(probe_hold(&name, Some(&driver)).is_ok());
}

/// A driver that plays a script and records the triplets it was sent.
#[derive(Default)]
struct Script {
    notices: VecDeque<Notice>,
    transfers: VecDeque<Result<Transfer, ScanError>>,
    pending: VecDeque<i16>,
    log: Vec<&'static str>,
    /// The Source refuses MSG_DISABLEDS, for this reason when it names one.
    refuses_disable: bool,
    disable_says: Option<ErrorKind>,
    /// The Source refuses MSG_ENDXFER.
    refuses_end: bool,
    /// The Source shows its own window when enabled.
    shows_window: bool,
    /// What the person changes in that window, as capability values a [`Desk`] takes on when enabled; `u32::MAX`
    /// makes the capability unreadable.
    window: Vec<(u16, u32)>,
    /// The next MSG_ENABLEDS fails for want of paper (TWCC_NOMEDIA); the one after it succeeds.
    empty_on_enable: bool,
    /// A stop the caller asks for while a page is transferred: set as a transfer starts.
    asks_in_transfer: Option<std::rc::Rc<std::cell::Cell<bool>>>,
}

/// [`super::run`] for a driver whose settings need no reading back.
fn run(d: &mut impl Driver, cancelled: &dyn Fn() -> bool, report: &dyn Fn(ScanEvent)) -> Result<TwainScan, ScanError> {
    super::run(d, Source::Feeder, cancelled, report, &mut |_| Ok(()))
}

impl Driver for Script {
    fn enable(&mut self) -> Result<bool, ScanError> {
        self.log.push("enable");
        if std::mem::take(&mut self.empty_on_enable) {
            return Err(ScanError::new(ErrorKind::FeederEmpty, "There is no paper to scan."));
        }
        Ok(self.shows_window)
    }
    fn wait(&mut self, deadline: Instant, cancelled: &dyn Fn() -> bool) -> Notice {
        if cancelled() {
            return Notice::Cancelled;
        }
        if Instant::now() >= deadline {
            return Notice::TimedOut(None);
        }
        self.notices.pop_front().unwrap_or(Notice::TimedOut(None))
    }
    fn transfer(&mut self, _limit: usize) -> Result<Transfer, ScanError> {
        self.log.push("transfer");
        if let Some(asked) = &self.asks_in_transfer {
            asked.set(true);
        }
        self.transfers.pop_front().unwrap_or(Err("no page".into()))
    }
    fn end_transfer(&mut self) -> Result<i16, ScanError> {
        self.log.push("end");
        if self.refuses_end {
            return Err("The TWAIN driver did not end the transfer.".into());
        }
        Ok(self.pending.pop_front().unwrap_or(0))
    }
    fn discard(&mut self) -> Result<(), ScanError> {
        self.log.push("discard");
        Ok(())
    }
    fn disable(&mut self) -> Result<(), ScanError> {
        self.log.push("disable");
        if self.refuses_disable {
            return Err(ScanError::new(self.disable_says.unwrap_or(ErrorKind::Other), "The TWAIN driver reported a failure."));
        }
        Ok(())
    }
}

fn page() -> Result<Transfer, ScanError> {
    Ok(Transfer::Page { dib: dib(4, 2, 24), dpi_x: 200.0, dpi_y: 200.0 })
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
    fn set_area(&mut self, width: f64, height: f64) -> Result<Edges, ScanError> {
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
fn a_page_with_its_bmp_header_fits_both_the_page_limit_and_what_is_left_of_the_scan() {
    let page = dib(4, 2, 24);
    let header = bmp(&page, (0.0, 0.0)).unwrap().len() - page.len();
    for total in [0, MAX_SCAN_BYTES - MAX_PAGE_BYTES / 2, MAX_SCAN_BYTES - 100, MAX_SCAN_BYTES - 5, MAX_SCAN_BYTES] {
        let budget = page_budget(total);
        let file = budget + header;
        assert!(budget == 0 || file <= MAX_PAGE_BYTES, "a page of {budget} DIB bytes makes a file over the page limit");
        assert!(budget == 0 || total + file <= MAX_SCAN_BYTES, "after {total} bytes, a page of {budget} DIB bytes passes the scan limit");
    }
    assert!(page_budget(0) > 0, "a scan starts with room for a page");
}

#[test]
fn no_transfer_is_asked_for_when_not_even_the_smallest_page_fits() {
    // The smallest page this reads is room's floor: one that fits is transferred, and with less left none is asked for.
    let smallest = dib(1, 1, 24);
    assert!(dib_len(&smallest, smallest.len()).is_ok(), "the smallest page is readable");
    let header = bmp(&smallest, (0.0, 0.0)).unwrap().len() - smallest.len();
    let just_fits = MAX_SCAN_BYTES - header - smallest.len();
    assert!(room(just_fits).is_some_and(|budget| budget >= smallest.len()));
    // Eight bytes left: the Source would feed a sheet whose page could not be kept.
    assert_eq!(room(MAX_SCAN_BYTES - header - 8), None, "a transfer was asked for with room for no page");
}

#[test]
fn a_scan_on_its_own_thread_sees_a_cancel_made_in_its_progress_report_before_its_next_step() {
    let cancel = std::cell::Cell::new(false);
    let seen = RefCell::new(Vec::new());
    let steps = on_own_thread(
        &|| {
            // Slow to answer, so a scan let go before it was asked would take its next step first.
            std::thread::sleep(Duration::from_millis(5));
            cancel.get()
        },
        &|event| {
            seen.borrow_mut().push(event);
            cancel.set(matches!(event, ScanEvent::Scanning));
        },
        |cancelled, report| {
            report(ScanEvent::ImagesScanned(1));
            let before = cancelled();
            report(ScanEvent::Scanning);
            (before, cancelled())
        },
    )
    .unwrap();
    assert_eq!(steps, (false, true), "the cancel made while reporting is seen at once");
    assert_eq!(*seen.borrow(), [ScanEvent::ImagesScanned(1), ScanEvent::Scanning]);
}

#[test]
fn a_scan_on_its_own_thread_hears_a_stop_while_it_reports_nothing() {
    // As while the driver warms up its lamp: no event is reported whose answer could carry the stop.
    let heard = on_own_thread(&|| true, &|_| {}, |cancelled, _| {
        let until = Instant::now() + Duration::from_secs(10);
        while !cancelled() && Instant::now() < until {
            std::thread::yield_now();
        }
        cancelled()
    });
    assert_eq!(heard, Ok(true));
}

#[test]
fn a_progress_report_that_panics_stops_the_scan_and_returns_its_panic() {
    // The caller's `Scanning` callback panics while the scan waits for its acknowledgment. The scan is let go and told
    // to stop, and the panic reaches the caller instead of the call hanging.
    let (done, finished) = std::sync::mpsc::channel();
    // What the scan's own cancel check said once its report returned: 0 not reached, 1 no, 2 yes.
    let told = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(0));
    let record = told.clone();
    std::thread::spawn(move || {
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            on_own_thread(
                &|| false,
                &|event| assert!(!matches!(event, ScanEvent::Scanning), "the host's progress callback failed"),
                |cancelled, report| {
                    report(ScanEvent::Scanning);
                    let stop = cancelled();
                    record.store(if stop { 2 } else { 1 }, Ordering::Release);
                    stop
                },
            )
        }));
        let _ = done.send(unwound.is_err());
    });
    let panicked = finished.recv_timeout(Duration::from_secs(10)).expect("the scan returned once its report panicked");
    assert!(panicked, "the report's panic reaches the caller");
    // The scan's thread is joined before the panic goes on, so its answer is in.
    assert_eq!(told.load(Ordering::Acquire), 2, "the scan was let go but not told to stop");
}

#[test]
fn a_panic_on_the_scans_own_thread_is_an_error_for_the_caller() {
    // Panics after an event, as a fault in reading a page would, and with nothing reported, as one while loading.
    for events in [1, 0] {
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            on_own_thread(&|| false, &|_| {}, |_, report| {
                (0..events).for_each(|_| report(ScanEvent::Scanning));
                std::panic::resume_unwind(Box::new("the scan panics"));
            })
        }));
        let Ok(ended) = unwound else { panic!("the scan's panic went on to the caller") };
        assert_eq!(ended.map_err(|e: ScanError| e.kind()), Err::<(), _>(ErrorKind::Other));
    }
}

#[test]
fn a_scan_thread_the_system_will_not_start_is_an_error_and_runs_nothing() {
    // A stack no system can reserve makes the thread's creation fail, as running out of threads would.
    let refused = std::thread::Builder::new().stack_size(usize::MAX / 2);
    let ran = AtomicBool::new(false);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        on_thread_from(refused, &|| false, &|_| {}, |_, _| ran.store(true, Ordering::Release))
    }));
    let Ok(Err(error)) = unwound else { panic!("a refused thread must be the scan's error, not a panic or a scan") };
    assert!(error.message().contains("thread"), "{error}");
    assert!(!ran.load(Ordering::Acquire), "the scan's work ran without its thread");
}

#[test]
fn a_resolution_the_driver_did_not_report_is_the_one_asked_only_when_its_window_stayed_hidden() {
    assert_eq!(page_dpi(300.0, true, 200), 300.0, "the driver's own report wins");
    assert_eq!(page_dpi(0.0, false, 200), 200.0, "read back before the scan, with no window to change it");
    assert_eq!(page_dpi(0.0, true, 200), 0.0, "the person may have chosen another in the driver's window");
}

#[test]
fn a_scan_cancelled_before_the_source_is_enabled_never_enables_it() {
    // A Source enabled without its window may start scanning at once, so a cancel already made stops before that.
    let mut script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), ..Script::default() };
    let cancelled = run(&mut script, &|| true, &|_| {});
    assert_eq!(cancelled.err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
    assert!(script.log.is_empty(), "{:?}", script.log);
}

#[test]
fn a_stop_while_the_first_page_is_awaited_cancels_the_scan_once_the_source_has_disabled() {
    // The caller asks during the wait, or the wait itself ends as cancelled, as for the application's quit request.
    for (asks, notice) in [(true, Notice::Ready), (false, Notice::Cancelled)] {
        let asked = RefCell::new(0);
        let cancelled = || {
            *asked.borrow_mut() += 1;
            // The check before the Source is enabled says no.
            asks && *asked.borrow() > 1
        };
        let mut waiting = Script { notices: [notice].into(), transfers: [page()].into(), ..Script::default() };
        let error = run(&mut waiting, &cancelled, &|_| {}).err().expect("no page was taken");
        assert_eq!((error.kind(), error.stop_outcome()), (ErrorKind::Cancelled, Some((Source::Feeder, StopOutcome::Cancelled))), "{error}");
        assert_eq!(waiting.log, ["enable", "disable"], "the caller asked: {asks}");
    }
}

#[test]
fn a_scan_stops_at_the_page_limit_and_keeps_the_pages_it_has() {
    // The driver has one page more than a scan keeps, and says each time that more are waiting.
    let mut endless = Script {
        notices: [Notice::Ready].into(),
        transfers: std::iter::repeat_with(page).take(MAX_PAGES + 1).collect(),
        pending: std::iter::repeat_n(-1, MAX_PAGES + 1).collect(),
        ..Script::default()
    };
    let scan = run(&mut endless, &|| false, &|_| {});
    assert!(!clean(&scan), "a scan cut short passed for a whole one");
    let scan = scan.expect("the pages are kept");
    assert_eq!(scan.files.len(), MAX_PAGES);
    assert!(scan.warning.is_some_and(|w| w.contains("limit")));
    assert!(endless.log.ends_with(&["discard", "disable"]), "the pages past the limit were left waiting");
}

#[test]
fn a_transfer_the_source_will_not_end_stops_the_scan_and_keeps_its_page() {
    let mut stuck =
        Script { notices: [Notice::Ready].into(), transfers: [page(), page()].into(), pending: [-1].into(), refuses_end: true, ..Script::default() };
    let scan = run(&mut stuck, &|| false, &|_| {});
    assert!(!clean(&scan), "a scan cut short passed for a whole one");
    let scan = scan.expect("the page is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("did not end the transfer")));
    assert_eq!(stuck.log, ["enable", "transfer", "end", "discard", "disable"]);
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
    // Ending the cancelled transfer leaves none pending: the Source is back in state 5, so it is disabled without
    // a reset, which belongs to state 6.
    let mut last =
        Script { transfers: [page(), Ok(Transfer::Cancelled)].into(), pending: [2, 0].into(), notices: [Notice::Ready].into(), ..Script::default() };
    run(&mut last, &|| false, &|_| {}).expect("the page received is kept");
    assert!(last.log.ends_with(&["end", "disable"]) && !last.log.contains(&"discard"), "{:?}", last.log);
    // A cancel before any page is the scan's error.
    let mut first =
        Script { transfers: [Ok(Transfer::Cancelled), page()].into(), pending: [1].into(), notices: [Notice::Ready].into(), ..Script::default() };
    assert_eq!(run(&mut first, &|| false, &|_| {}).err().map(|e| e.kind()), Some(ErrorKind::Cancelled));
}

#[test]
fn a_stop_asked_during_a_transfer_the_source_cancels_is_a_stop_that_took_effect() {
    let cancel_in_transfer = |asks: bool, refuses_disable: bool| {
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut script = Script {
            transfers: [Ok(Transfer::Cancelled)].into(),
            notices: [Notice::Ready].into(),
            asks_in_transfer: asks.then(|| asked.clone()),
            refuses_disable,
            ..Script::default()
        };
        let error = run(&mut script, &|| asked.get(), &|_| {}).err().expect("no page was received");
        error.stop_outcome().map(|(_, stop)| stop)
    };
    // The caller asks while the page is transferred, and the Source answers the transfer with a cancel.
    assert_eq!(cancel_in_transfer(true, false), Some(StopOutcome::Cancelled));
    // A Source that then does not go back to state 4 has not confirmed it.
    assert_eq!(cancel_in_transfer(true, true), Some(StopOutcome::Unconfirmed));
    // A cancel at the scanner with no stop asked has no stop to report.
    assert_eq!(cancel_in_transfer(false, false), None);
}

#[test]
fn a_setting_the_driver_could_not_read_leaves_the_source_unknown_not_inferred() {
    let glass = Settings::new(Source::Glass, 200, Colour::Gray, Paper::Letter);
    let feeder = Settings { source: Source::Feeder, ..glass };
    // A driver that has no feeder setting has no feeder: its pages come from the glass.
    let mut feederless = sheet_feeder();
    feederless.values.remove(&CAP_FEEDERENABLED);
    assert_eq!(effective_settings(&mut feederless, glass).map(|(source, _)| source).ok(), Some(Source::Glass));
    // A feeder setting that fails to read may be on: the source is unknown.
    let mut unread = sheet_feeder();
    unread.unreadable.push(CAP_FEEDERENABLED);
    assert!(effective_settings(&mut unread, glass).is_err(), "an unread feeder setting was taken for the glass");
    // So it is when the feeder reads off and whether the driver chooses the source itself fails to read.
    let mut unread = sheet_feeder();
    unread.values.insert(CAP_FEEDERENABLED, Container::One(0));
    assert_eq!(effective_settings(&mut unread, glass).map(|(source, _)| source).ok(), Some(Source::Glass));
    unread.unreadable.push(CAP_AUTOMATICSENSEMEDIUM);
    assert!(effective_settings(&mut unread, glass).is_err(), "pages the driver may have taken from its feeder were named the glass's");
    // A one-sided job's driver without a two-sided setting scans one side; one that fails to read it may scan both.
    let mut one_sided = sheet_feeder();
    one_sided.values.remove(&CAP_DUPLEXENABLED);
    assert_eq!(effective_settings(&mut one_sided, feeder).map(|(source, _)| source).ok(), Some(Source::Feeder));
    let mut unread = sheet_feeder();
    unread.unreadable.push(CAP_DUPLEXENABLED);
    assert!(effective_settings(&mut unread, feeder).is_err(), "an unread two-sided setting was taken for one side");
}

#[test]
fn an_empty_first_transfer_turns_an_automatic_scan_to_the_glass_only_once_the_source_has_disabled() {
    // A feeder that cannot sense paper says a page is ready, then answers the first transfer with TWCC_NOMEDIA: no page
    // arrived, so an automatic scan turns to the glass, but only on a Source that disabled cleanly.
    let desk = |refuses_disable: bool| {
        let mut caps = sheet_feeder();
        // This scanner can turn its feeder off and scan the glass.
        caps.accepts = |cap, value| match cap {
            ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
            _ => Some(true),
        };
        let transfers = vec![Err(ScanError::new(ErrorKind::FeederEmpty, "There is no paper to scan.")), page()];
        let script = Script { notices: [Notice::Ready, Notice::Ready].into(), transfers: transfers.into(), refuses_disable, ..Script::default() };
        Desk { caps, script }
    };
    let auto = Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter);
    let mut clean = desk(false);
    let scan = scan_with(&mut clean, auto, &|| false, &|_| {}).expect("the glass is scanned");
    assert_eq!(scan.source, Source::Glass, "an empty feeder that sent no page did not turn to the glass");
    assert_eq!(clean.script.log.iter().filter(|s| **s == "enable").count(), 2, "a feeder scan, then a glass scan");
    // The same empty transfer, on a Source that will not disable: no glass scan is configured on it.
    let mut stuck = desk(true);
    let error = scan_with(&mut stuck, auto, &|| false, &|_| {}).err().expect("no glass scan");
    assert_ne!(error.kind(), ErrorKind::FeederEmpty, "{error}");
    assert_eq!(stuck.script.log.iter().filter(|s| **s == "enable").count(), 1, "a glass scan ran on a Source still enabled");
}

#[test]
fn a_stop_asked_as_the_feeder_proves_empty_keeps_its_outcome_and_configures_no_glass_scan() {
    let empty = || Err(ScanError::new(ErrorKind::FeederEmpty, "There is no paper to scan."));
    // The request stands only at the feeder attempt's last check, after its transfer found no paper.
    let checks = RefCell::new(0);
    let mut dry = Script { notices: [Notice::Ready].into(), transfers: [empty()].into(), ..Script::default() };
    let _ = run(
        &mut dry,
        &|| {
            *checks.borrow_mut() += 1;
            false
        },
        &|_| {},
    );
    let last = *checks.borrow();
    let mut caps = sheet_feeder();
    // This scanner can turn its feeder off and scan the glass.
    caps.accepts = |cap, value| match cap {
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    let script = Script { notices: [Notice::Ready, Notice::Ready].into(), transfers: [empty(), page()].into(), ..Script::default() };
    let mut desk = Desk { caps, script };
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() >= last
    };
    let error =
        scan_with(&mut desk, Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter), &cancelled, &|_| {}).err().expect("no glass scan");
    assert_eq!(error.stop_outcome(), Some((Source::Feeder, StopOutcome::Failed)), "the feeder attempt's stop outcome was lost: {error}");
    assert_eq!(desk.caps.values.get(&CAP_FEEDERENABLED), Some(&Container::One(1)), "the glass was configured after the stop");
}

#[test]
fn a_stop_asked_while_the_drivers_settings_say_the_feeder_is_empty_configures_no_glass_scan() {
    let mut caps = sheet_feeder();
    // This scanner can turn its feeder off and scan the glass, and its feeder says it holds no paper: the feeder
    // attempt ends at the driver's settings, before any transfer could check for a stop.
    caps.accepts = |cap, value| match cap {
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    caps.values.extend([(CAP_PAPERDETECTABLE, Container::One(1)), (CAP_FEEDERLOADED, Container::One(0))]);
    let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), ..Script::default() };
    let mut desk = Desk { caps, script };
    let error = scan_with(&mut desk, Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter), &|| true, &|_| {}).err().expect("no glass scan");
    assert_eq!(error.stop_outcome(), Some((Source::Feeder, StopOutcome::Failed)), "the stop is not with the feeder attempt's error: {error}");
    assert_eq!(desk.caps.values.get(&CAP_FEEDERENABLED), Some(&Container::One(1)), "the glass was configured after the stop");
}

#[test]
fn a_stop_asked_while_an_empty_feeder_refuses_to_start_configures_no_glass_scan() {
    let mut caps = sheet_feeder();
    // This scanner can turn its feeder off and scan the glass, and its feeder cannot say whether it holds paper: only
    // enabling the Source finds it empty.
    caps.accepts = |cap, value| match cap {
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), empty_on_enable: true, ..Script::default() };
    let mut desk = Desk { caps, script };
    // The stop is asked after the check that comes before the Source is enabled.
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() > 1
    };
    let error =
        scan_with(&mut desk, Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter), &cancelled, &|_| {}).err().expect("no glass scan");
    assert_eq!(error.stop_outcome(), Some((Source::Feeder, StopOutcome::Failed)), "the stop is not with the feeder attempt's error: {error}");
    assert_eq!(desk.script.log.iter().filter(|s| **s == "enable").count(), 1, "the glass scan was started after the stop");
    assert_eq!(desk.caps.values.get(&CAP_FEEDERENABLED), Some(&Container::One(1)), "the glass was configured after the stop");
}

#[test]
fn an_explicit_feeder_scan_that_finds_no_paper_during_its_transfer_says_the_feeder_is_empty() {
    let transfers = vec![Err(ScanError::new(ErrorKind::FeederEmpty, "There is no paper to scan."))];
    let script = Script { notices: [Notice::Ready].into(), transfers: transfers.into(), ..Script::default() };
    let mut desk = Desk { caps: sheet_feeder(), script };
    let feeder = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter);
    let error = scan_with(&mut desk, feeder, &|| false, &|_| {}).err().expect("no page");
    assert_eq!(error.kind(), ErrorKind::FeederEmpty, "the caller lost the documented reason: {error}");
    assert_eq!(desk.script.log.iter().filter(|s| **s == "enable").count(), 1, "one scan only");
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
    // A jam stays the reason when the Source then also will not disable, so the caller can say what to clear.
    let mut jammed = desk(vec![Err(ScanError::new(ErrorKind::PaperJam, "The paper jammed."))]);
    let error = scan_with(&mut jammed, auto, &|| false, &|_| {}).err().expect("no page");
    assert_eq!(error.kind(), ErrorKind::PaperJam, "{error}");
    assert!(error.message().contains("jammed") && error.message().contains("did not end the scan"), "{error}");
    // With no earlier failure, the refusal is the reason, except one that says no paper: that is not an empty feeder.
    for (says, reason) in [(ErrorKind::Offline, ErrorKind::Offline), (ErrorKind::FeederEmpty, ErrorKind::Other)] {
        let mut silent = desk(vec![]);
        (silent.script.notices, silent.script.disable_says) = ([Notice::Close, Notice::Ready].into(), Some(says));
        let error = scan_with(&mut silent, auto, &|| false, &|_| {}).err().expect("no page");
        assert_eq!(error.kind(), reason, "{error}");
        assert_eq!(silent.script.log.iter().filter(|s| **s == "enable").count(), 1, "one scan only");
    }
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
    let unreadable = Ok(Transfer::Page { dib: vec![0; 8], dpi_x: 200.0, dpi_y: 200.0 });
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
    // Or to one side of it.
    let mut one = desk(vec![(CAP_FEEDERENABLED, 1), (CAP_DUPLEXENABLED, 0)]);
    assert_eq!(scan_with(&mut one, at(Source::Glass), &|| false, &|_| {}).expect("one page").source, Source::Feeder);
    // A feeder job whose driver no longer says which source it uses: no page is taken under a guessed name.
    let mut silent = desk(vec![(CAP_FEEDERENABLED, u32::MAX)]);
    let refused = scan_with(&mut silent, at(Source::Feeder), &|| false, &|_| {}).err().expect("the pages cannot be named");
    assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
    assert!(!silent.script.log.contains(&"transfer") && silent.script.log.contains(&"discard"), "{:?}", silent.script.log);
    // Nor when the person left the choice of source to the driver, whose feeder setting then says nothing of it.
    let mut choosing = desk(vec![(CAP_AUTOMATICSENSEMEDIUM, 1)]);
    let refused = scan_with(&mut choosing, at(Source::Feeder), &|| false, &|_| {}).err().expect("the pages cannot be named");
    assert_eq!(refused.kind(), ErrorKind::Unsupported, "{refused}");
}

#[test]
fn a_stop_before_the_first_page_names_the_source_the_drivers_window_chose() {
    // A feeder job the person turned to the glass in the driver's own window.
    let mut caps = sheet_feeder();
    caps.accepts = |cap, value| match cap {
        ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
        _ => Some(true),
    };
    let window = vec![(CAP_FEEDERENABLED, 0), (ICAP_AUTOMATICDESKEW, 0)];
    let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), shows_window: true, window, ..Script::default() };
    let mut turned = Desk { caps, script };
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        // The checks before enabling and before waiting say no; the next, before the first transfer, says yes.
        *asked.borrow() > 2
    };
    let feeder = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter);
    let stopped = scan_with(&mut turned, feeder, &cancelled, &|_| {}).err().expect("no page was taken");
    assert!(!turned.script.log.contains(&"transfer"), "{:?}", turned.script.log);
    assert_eq!(stopped.stop_outcome(), Some((Source::Glass, StopOutcome::Cancelled)), "the stop is named by the source asked for");
}

#[test]
fn a_first_page_of_unknown_resolution_is_not_given_a_later_pages() {
    // The driver showed its own window and gave no resolution for its first page, then one for its second.
    let unknown = Ok(Transfer::Page { dib: dib(4, 2, 24), dpi_x: 0.0, dpi_y: 0.0 });
    let mut script = Script {
        notices: [Notice::Ready].into(),
        transfers: [unknown, page()].into(),
        pending: [1, 0].into(),
        shows_window: true,
        ..Script::default()
    };
    let scan = run(&mut script, &|| false, &|_| {}).expect("both pages are kept");
    assert_eq!(scan.files.len(), 2);
    assert!(scan.page_dpi[1].0 > scan.page_dpi[0].0, "{:?}", scan.page_dpi);
    assert_eq!(scan.dpi, scan.page_dpi[0].0, "the scan's resolution is its first page's, unknown here");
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
            caps.values.extend([(CAP_PAPERDETECTABLE, Container::One(1)), (CAP_FEEDERLOADED, Container::One(loaded))]);
            let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), ..Script::default() };
            let mut desk = Desk { caps, script };
            let settings = Settings::new(source, 200, Colour::Gray, Paper::Letter);
            let events = RefCell::new(Vec::new());
            let scan = scan_with(&mut desk, settings, &|| false, &|event| events.borrow_mut().push(event)).expect("one page");
            assert_eq!(scan.files.len(), 1);
            assert_eq!(events.into_inner(), [ScanEvent::Scanning, ScanEvent::ImagesScanned(1)], "the app hears that the scan has begun");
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
fn a_feeder_that_cannot_detect_paper_is_tried_even_when_it_reports_none_loaded() {
    let letter = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter);
    // Only a feeder that says it can detect paper is empty when it reports none loaded.
    for (detectable, empty) in [(None, false), (Some(0), false), (Some(1), true)] {
        let mut driver = sheet_feeder();
        driver.values.insert(CAP_FEEDERLOADED, Container::One(0));
        if let Some(detectable) = detectable {
            driver.values.insert(CAP_PAPERDETECTABLE, Container::One(detectable));
        }
        // Configured in full, or refused only as an empty feeder: no other error passes for either.
        match configure(&mut driver, letter) {
            Ok(_) => assert!(!empty, "a feeder that can detect paper and reports none was configured"),
            Err(e) => assert!(empty && e.kind() == ErrorKind::FeederEmpty, "paper detectable: {detectable:?}: {e}"),
        }
    }
    // An automatic scan scans such a feeder, and turns to the glass only when the driver itself finds no paper.
    for (no_paper, took) in [(false, Source::Feeder), (true, Source::Glass)] {
        let mut caps = sheet_feeder();
        caps.accepts = |cap, value| match cap {
            ICAP_XRESOLUTION | ICAP_YRESOLUTION => Some(value != fix32(300.0)),
            _ => Some(true),
        };
        caps.values.insert(CAP_FEEDERLOADED, Container::One(0));
        let script = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), empty_on_enable: no_paper, ..Script::default() };
        let mut desk = Desk { caps, script };
        let auto = Settings::new(Source::Auto, 200, Colour::Gray, Paper::Letter);
        let scan = scan_with(&mut desk, auto, &|| false, &|_| {}).expect("one page");
        assert_eq!(scan.source, took, "the driver found no paper: {no_paper}");
        assert_eq!(desk.script.log.iter().filter(|s| **s == "enable").count(), 1 + usize::from(no_paper));
    }
}

#[test]
fn every_page_of_a_feeder_arrives_in_order_and_the_source_is_disabled() {
    let (first, second) = (dib_filled(4, 2, 24, 0x11), dib_filled(4, 2, 24, 0x22));
    let transfers = [&first, &second].map(|dib| Ok(Transfer::Page { dib: dib.clone(), dpi_x: 200.0, dpi_y: 200.0 }));
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: transfers.into(), pending: [-1, 0].into(), ..Script::default() };
    let events = RefCell::new(Vec::new());
    let scan = run(&mut driver, &|| false, &|e| events.borrow_mut().push(e)).expect("two pages");
    assert_eq!(scan.files.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["page-0001.bmp", "page-0002.bmp"]);
    // Each file holds its own page's image, in the order the driver sent them.
    assert!(scan.files[0].1.ends_with(&first[40..]) && scan.files[1].1.ends_with(&second[40..]), "the pages' images are out of order");
    assert!(scan.warning.is_none());
    assert_eq!(events.into_inner(), [ScanEvent::ImagesScanned(1), ScanEvent::ImagesScanned(2)]);
    assert_eq!(driver.log.last(), Some(&"disable"));
}

#[test]
fn cancelling_between_pages_keeps_the_pages_received_and_discards_the_rest_before_disabling() {
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        // The checks before enabling, before waiting and before the first page say no; the next, after it, says yes.
        *asked.borrow() > 3
    };
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: [page(), page()].into(), pending: [-1, -1].into(), ..Script::default() };
    let scan = run(&mut driver, &cancelled, &|_| {}).expect("the first page is kept");
    assert_eq!(scan.files.len(), 1);
    assert!(scan.warning.is_some_and(|w| w.contains("cancelled")));
    // Both calls must happen: a missing one would compare as `None`, which sorts first.
    let order = |step| driver.log.iter().position(|s| *s == step).unwrap_or_else(|| panic!("no {step}: {:?}", driver.log));
    assert!(order("discard") < order("disable"), "the waiting pages are dropped first: {:?}", driver.log);
    assert_eq!(scan.stop, Some(StopOutcome::Cancelled), "the Source went back to state 4 after the stop");
}

#[test]
fn a_stop_the_source_does_not_confirm_keeps_the_pages_and_is_not_reported_as_cancelled() {
    // A page, then the stop; the Source refuses to disable, so it may still be scanning.
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() > 3
    };
    let mut driver = Script {
        notices: [Notice::Ready].into(),
        transfers: [page(), page()].into(),
        pending: [-1, -1].into(),
        refuses_disable: true,
        ..Script::default()
    };
    let scan = run(&mut driver, &cancelled, &|_| {}).expect("the first page is kept");
    assert_eq!(scan.files.len(), 1);
    assert_eq!(scan.stop, Some(StopOutcome::Unconfirmed));
    assert!(scan.warning.is_some_and(|w| w.contains("did not confirm")));
    // With no page, the error carries the source and the outcome, and does not read as a cancel that took effect.
    let mut waiting = Script { notices: [Notice::Ready].into(), refuses_disable: true, ..Script::default() };
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() > 1
    };
    let error = run(&mut waiting, &cancelled, &|_| {}).err().expect("no page arrived");
    assert_eq!(error.stop_outcome(), Some((Source::Feeder, StopOutcome::Unconfirmed)));
    assert_ne!(error.kind(), ErrorKind::Cancelled, "an unconfirmed stop is not a cancel that took effect");
}

#[test]
fn a_stop_asked_after_the_last_page_finds_the_scan_completed() {
    // The request arrives once the driver has no page left, so the scan never acts on it.
    let asked = RefCell::new(0);
    let cancelled = || {
        *asked.borrow_mut() += 1;
        *asked.borrow() > 3
    };
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), pending: [0].into(), ..Script::default() };
    let scan = run(&mut driver, &cancelled, &|_| {}).expect("the page is kept");
    assert_eq!(scan.files.len(), 1);
    assert_eq!(scan.stop, Some(StopOutcome::Completed));
    // No request, no outcome.
    let mut quiet = Script { notices: [Notice::Ready].into(), transfers: [page()].into(), pending: [0].into(), ..Script::default() };
    assert_eq!(run(&mut quiet, &|| false, &|_| {}).expect("the page is kept").stop, None);
}

#[test]
fn a_stop_asked_after_the_last_page_of_a_failed_or_undisabled_scan_is_not_completed() {
    let jam = || Err(ScanError::new(ErrorKind::PaperJam, "The paper jammed."));
    let scripts = || {
        [
            // A jam after a kept page, a jam before any page, a clean scan whose Source will not disable, and a Source
            // that never sent a page.
            Script { notices: [Notice::Ready].into(), transfers: [page(), jam()].into(), pending: [-1, 0].into(), ..Script::default() },
            Script { notices: [Notice::Ready].into(), transfers: [jam()].into(), pending: [0].into(), ..Script::default() },
            Script { notices: [Notice::Ready].into(), transfers: [page()].into(), pending: [0].into(), refuses_disable: true, ..Script::default() },
            Script::default(),
        ]
    };
    let expected = [StopOutcome::Failed, StopOutcome::Failed, StopOutcome::Unconfirmed, StopOutcome::Failed];
    for ((mut dry, mut driver), outcome) in scripts().into_iter().zip(scripts()).zip(expected) {
        // The request stands only at the scan's last check, after the transfers stopped looking for it.
        let checks = RefCell::new(0);
        let _ = run(
            &mut dry,
            &|| {
                *checks.borrow_mut() += 1;
                false
            },
            &|_| {},
        );
        let last = *checks.borrow();
        let asked = RefCell::new(0);
        let cancelled = || {
            *asked.borrow_mut() += 1;
            *asked.borrow() >= last
        };
        let stop = match run(&mut driver, &cancelled, &|_| {}) {
            Ok(scan) => scan.stop,
            Err(error) => error.stop_outcome().map(|(_, stop)| stop),
        };
        assert_eq!(stop, Some(outcome));
    }
}

#[test]
fn a_failed_transfer_ends_it_and_returns_the_source_to_state_five_before_disabling() {
    // After the jam, MSG_ENDXFER says how many sheets are left: none puts the Source in state 5 (disable next); some
    // leave it in state 6, where they are reset first.
    for (left, ending) in [(0, &["end", "disable"][..]), (2, &["end", "discard", "disable"][..])] {
        let mut driver = Script {
            notices: [Notice::Ready].into(),
            transfers: [page(), Err("The paper jammed.".into())].into(),
            pending: [-1, left].into(),
            ..Script::default()
        };
        let scan = run(&mut driver, &|| false, &|_| {}).expect("the first page is kept");
        assert_eq!(scan.files.len(), 1);
        assert!(scan.warning.is_some_and(|w| w.contains("jammed")));
        assert!(driver.log.ends_with(ending), "{left} left: {:?}", driver.log);
        assert_eq!(driver.log.iter().filter(|s| **s == "end").count(), 2, "{:?}", driver.log);
    }
}

#[test]
fn a_scan_that_ends_before_any_page_is_an_error() {
    // The driver closes the scan with no page, as when the person closes the driver's own window: the error says so.
    for shows_window in [false, true] {
        let mut closed = Script { notices: [Notice::Close].into(), shows_window, ..Script::default() };
        let error = run(&mut closed, &|| false, &|_| {}).err().expect("no page");
        assert!(error.message().contains("no pages"), "window shown: {shows_window}: {error}");
    }
    let mut silent = Script::default();
    assert!(run(&mut silent, &|| false, &|_| {}).is_err_and(|e| e.message().contains("in time")));
    // One that failed while it was waited for has said what is wrong.
    let off = ScanError::new(ErrorKind::Offline, "The scanner is turned off.");
    let mut failing = Script { notices: [Notice::TimedOut(Some(off))].into(), ..Script::default() };
    let error = run(&mut failing, &|| false, &|_| {}).err().expect("no page");
    assert_eq!(error.kind(), ErrorKind::Offline, "{error}");
    assert!(error.message().contains("in time") && error.message().contains("turned off"), "{error}");
    let jam = ScanError::new(ErrorKind::PaperJam, "The paper jammed.");
    let mut jammed = Script { notices: [Notice::Ready].into(), transfers: [Err(jam)].into(), ..Script::default() };
    let failed = run(&mut jammed, &|| false, &|_| {});
    assert!(failed.is_err_and(|e| e.kind() == ErrorKind::PaperJam), "the caller can tell a jam from other failures");
}

#[test]
fn a_source_whose_two_sided_setting_cannot_be_read_is_not_taken_for_one_sided() {
    // A duplex Source answers the request to turn two-sided scanning off with TWRC_CHECKSTATUS, and reading either
    // two-sided capability then fails: nothing shows it scans one side.
    let mut unknown = sheet_feeder();
    unknown.values.insert(CAP_DUPLEX, Container::One(1));
    unknown.values.insert(CAP_DUPLEXENABLED, Container::One(1));
    unknown.accepts = |cap, value| match cap {
        CAP_DUPLEXENABLED => Some(value == 1),
        CAP_FEEDERENABLED => Some(value == 1),
        _ => Some(true),
    };
    unknown.unreadable = vec![CAP_DUPLEXENABLED, CAP_DUPLEX];
    let refused = configure(&mut unknown, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter));
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "its pages might hold both sides");
    // A Source with neither capability scans one side only, and still does.
    let mut simplex = sheet_feeder();
    simplex.values.remove(&CAP_DUPLEX);
    simplex.accepts = |cap, value| match cap {
        CAP_DUPLEXENABLED => None,
        CAP_FEEDERENABLED => Some(value == 1),
        _ => Some(true),
    };
    assert!(configure(&mut simplex, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).is_ok());
}

#[test]
fn a_duplex_source_that_keeps_two_sided_scanning_on_is_not_used_for_one_side() {
    // A duplex unit whose two-sided setting reads on and refuses to go off.
    let mut stuck = sheet_feeder();
    stuck.values.insert(CAP_DUPLEX, Container::One(1));
    stuck.values.insert(CAP_DUPLEXENABLED, Container::One(1));
    stuck.accepts = |cap, value| match cap {
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => (value == 1).then_some(true),
        _ => Some(true),
    };
    assert!(probe(&mut stuck).iter().all(|p| p.mode != Source::Feeder), "a one-sided feeder is not offered");
    let refused = configure(&mut stuck, feeder_scan());
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "both sides would come back as one-sided pages");
    // A Source that refuses the write but reads it off, or has no duplex unit at all, scans one side.
    stuck.values.insert(CAP_DUPLEXENABLED, Container::One(0));
    assert!(configure(&mut stuck, feeder_scan()).is_ok());
    assert!(configure(&mut sheet_feeder(), feeder_scan()).is_ok());
}

#[test]
fn a_grid_point_half_a_dpi_from_a_whole_resolution_offers_it() {
    // X reaches 304.5 dpi on its grid and Y offers only 304.5: both take the 304 and 305 dpi a scan may ask for, as
    // `configure` reads back 304.5 for either.
    let x = Container::Range { min: fix32(301.5), max: fix32(304.5), step: fix32(3.0) };
    let y = Container::One(fix32(304.5));
    assert!(accepts(&x, 305), "the grid point is exactly half a dpi away");
    assert_eq!(common_dpi(&x, &y), [304, 305]);
    // Past the range's end by more than half a dpi, or between grid points, it is not offered.
    assert!(!accepts(&x, 306) && !accepts(&x, 303) && !accepts(&x, 300));
}

#[test]
fn axes_whose_ranges_overlap_offer_the_resolutions_they_share() {
    // Neither range reaches a usual resolution, and no end of either lies on the other's grid (X 301, 305, … 341;
    // Y 303, 309, … 345), yet both take 309, 321 and 333 dpi: only the walk over the part they share finds them.
    let mut caps = sheet_feeder();
    caps.values.insert(ICAP_XRESOLUTION, Container::Range { min: fix32(301.0), max: fix32(341.0), step: fix32(4.0) });
    caps.values.insert(ICAP_YRESOLUTION, Container::Range { min: fix32(303.0), max: fix32(345.0), step: fix32(6.0) });
    let profiles = probe(&mut caps);
    assert!(!profiles.is_empty(), "the scanner offers resolutions both axes take");
    for profile in &profiles {
        assert!(profile.resolutions.contains(&309) && profile.resolutions.contains(&333), "{:?}", profile.resolutions);
        assert!(profile.resolutions.iter().all(|dpi| (303..=341).contains(dpi)), "{:?}", profile.resolutions);
    }
    // X 320.5 to 321.5 in steps of 1 and Y 317 to 329 in steps of 3 both take 320, half a dpi below X's start.
    let x = Container::Range { min: fix32(320.5), max: fix32(321.5), step: fix32(1.0) };
    let y = Container::Range { min: fix32(317.0), max: fix32(329.0), step: fix32(3.0) };
    assert!(common_dpi(&x, &y).contains(&320), "{:?}", common_dpi(&x, &y));
    // Axes that report the same range offer what that range offers alone.
    let same = Container::Range { min: fix32(100.0), max: fix32(600.0), step: fix32(100.0) };
    assert_eq!(common_dpi(&same, &same), dpi_choices(&same));
    // Listed values: 320.5 on one axis is within half a dpi of 320, which the other lists, as acquisition reads it.
    let (x, y) = (Container::List(vec![fix32(320.5)]), Container::List(vec![fix32(320.0)]));
    assert_eq!(common_dpi(&x, &y), [320], "a usable listed resolution was refused");
    // More than half a dpi away on either axis is still refused.
    let (x, y) = (Container::List(vec![fix32(320.6)]), Container::List(vec![fix32(320.0)]));
    assert!(common_dpi(&x, &y).is_empty(), "{:?}", common_dpi(&x, &y));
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
    // The current item is the one CurrentIndex names; an index past the list leaves the first.
    for (index, current) in [(0u32, 150.0), (1, 300.0), (2, 150.0)] {
        list[6..10].copy_from_slice(&index.to_le_bytes());
        let named = parse_container(TWON_ENUMERATION, &list).and_then(|container| container.current());
        assert_eq!(named, Some(fix32(current)), "CurrentIndex {index}");
    }
    let mut runaway = list.clone();
    runaway[2..6].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(container_len(TWON_ENUMERATION, &runaway), None);
}

#[test]
fn a_damaged_container_is_refused_or_its_stated_length_is_enough_to_read_it() {
    let mut list = Vec::new();
    list.extend_from_slice(&TWTY_FIX32.to_le_bytes());
    list.extend_from_slice(&4u32.to_le_bytes());
    list.extend_from_slice(&[0; 8]);
    for dpi in [75.0, 150.0, 300.0, 600.0] {
        list.extend_from_slice(&fix32(dpi).to_le_bytes());
    }
    for con_type in [TWON_ONEVALUE, TWON_ENUMERATION, TWON_ARRAY, TWON_RANGE] {
        hammer(&HammerConfig::new("capability container", 1_000), &list, move |reply| {
            // As `Memory::read` does: the length from the reply's start, then only what the reply holds of it.
            let Some(bytes) = container_len(con_type, reply).and_then(|len| reply.get(..len)) else { return };
            let numeric = u16_at(bytes, 0).and_then(item_size).is_some_and(|size| size <= 4);
            let container = parse_container(con_type, bytes);
            assert_eq!(container.is_some(), numeric, "the stated length did not cover the container");
            if let Some(container) = container {
                assert!(dpi_choices(&container).iter().all(|&dpi| accepts(&container, dpi)), "{container:?} offers a value it refuses");
            }
        });
    }
}

#[test]
fn a_damaged_page_is_refused_or_becomes_a_bmp_whose_pixels_start_inside_it() {
    for (label, page) in [("page with a palette", dib(9, 3, 1)), ("page with a colour profile", v5(b"MBED", 128, 16))] {
        hammer(&HammerConfig::new(label, 2_000), &page, |reply| {
            // As `Memory::read` does: the length from the reply's start, then only what the reply holds of it.
            let Some(page) = dib_len(&reply[..reply.len().min(128)], 1 << 20).ok().and_then(|len| reply.get(..len)) else { return };
            let file = bmp(page, (300.0, 200.0)).expect("a page whose length could be read is a BMP");
            let pixels = u32_at(&file, 10).expect("an offset") as usize;
            assert!(pixels < file.len(), "the pixels start at {pixels} of a {}-byte file", file.len());
        });
    }
}

/// A 1×1, 24-bit page with a BITMAPV5HEADER (124 bytes): one padded row of pixels, then a 16-byte profile.
fn v5(cs_type: &[u8; 4], profile: u32, size: u32) -> Vec<u8> {
    let mut dib = vec![0u8; 124];
    dib[0..4].copy_from_slice(&124u32.to_le_bytes());
    dib[4..8].copy_from_slice(&1i32.to_le_bytes());
    dib[8..12].copy_from_slice(&1i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&24u16.to_le_bytes());
    // The colour-space type is stored as a little-endian number whose bytes read the tag backwards.
    dib[56..60].copy_from_slice(&u32::from_be_bytes(*cs_type).to_le_bytes());
    dib[112..116].copy_from_slice(&profile.to_le_bytes());
    dib[116..120].copy_from_slice(&size.to_le_bytes());
    dib.extend_from_slice(&[1, 2, 3, 0]);
    dib.extend_from_slice(&[7; 16]);
    dib
}

#[test]
fn a_v5_page_keeps_the_colour_profile_that_follows_its_pixels() {
    let embedded = v5(b"MBED", 128, 16);
    assert_eq!(dib_len(&embedded, usize::MAX), Ok(144), "the profile after the pixels is part of the page");
    let file = bmp(&embedded, (0.0, 0.0)).expect("a BMP");
    assert_eq!(&file[file.len() - 16..], &[7; 16], "the file keeps the profile its header names");
    // A linked profile's data, the profile's file name, follows the pixels the same way and is kept the same way.
    assert_eq!(dib_len(&v5(b"LINK", 128, 16), usize::MAX), Ok(144), "the file name the header points to is part of the page");
    // Without an embedded or linked profile, the page ends with its pixels, as before.
    assert_eq!(dib_len(&v5(b"sRGB", 0, 0), usize::MAX), Ok(128));
    // A profile past the data limit is refused as the limit, and one that overlaps the header is unreadable.
    assert!(dib_len(&embedded, 140).is_err_and(|e| e.kind() == ErrorKind::Limit));
    assert!(dib_len(&v5(b"MBED", 40, 16), usize::MAX).is_err());
    // The pixels take bytes 124 to 127: a profile starting among them is unreadable, at their end it is not.
    assert!(dib_len(&v5(b"MBED", 124, 16), usize::MAX).is_err(), "a profile overlapping the pixels");
    assert!(dib_len(&v5(b"LINK", 126, 16), usize::MAX).is_err(), "a linked name overlapping the pixels");
}

#[test]
fn a_page_becomes_a_bmp_whose_pixels_start_after_its_palette() {
    let mono = dib(9, -3, 1);
    assert_eq!(dib_len(&mono, usize::MAX), Ok(mono.len()), "a top-down page is read too");
    let file = bmp(&mono, (0.0, 0.0)).expect("a BMP");
    assert_eq!(&file[..2], b"BM");
    let offset = u32_at(&file, 10).expect("an offset") as usize;
    assert_eq!(offset, 14 + 40 + 2 * 4, "the two palette entries come before the pixels");
    assert_eq!(file.len(), 14 + mono.len());
    // A header that gives no count has a full palette up to 8 bits a pixel, as a grey page's, and none above.
    let starts = |page: &[u8]| bmp(page, (0.0, 0.0)).and_then(|file| u32_at(&file, 10)).expect("an offset") as usize;
    for (bits, colours) in [(4, 16), (8, 256), (24, 0)] {
        let page = dib(9, 3, bits);
        assert_eq!(dib_len(&page, usize::MAX), Ok(page.len()), "{bits} bits a pixel");
        assert_eq!(starts(&page), 14 + 40 + colours * 4, "{bits} bits a pixel");
    }
    // One that gives a count (biClrUsed) has that many: here 3 of the 16 a 4-bit page may have.
    let mut few = dib(9, 3, 4);
    few[32..36].copy_from_slice(&3u32.to_le_bytes());
    few.drain(40 + 3 * 4..40 + 16 * 4);
    assert_eq!(dib_len(&few, usize::MAX), Ok(few.len()));
    assert_eq!(starts(&few), 14 + 40 + 3 * 4);
    assert!(dib_len(&dib(40, 40, 24), 1024).is_err(), "a page over the limit is refused");
    assert!(dib_len(&dib(0, 4, 24), usize::MAX).is_err());
}

#[test]
fn a_page_whose_header_makes_no_sense_is_refused_and_not_saved_as_a_file_that_will_not_open() {
    // Only a Windows header's size says where the pixels start.
    for (size, known) in [(41u32, false), (52, true), (56, true), (64, false), (108, true)] {
        let mut page = dib(9, 3, 24);
        page[..4].copy_from_slice(&size.to_le_bytes());
        assert_eq!(dib_len(&page, usize::MAX).is_ok(), known, "a {size}-byte header");
    }
    // One plane, and each compression with the bits a pixel it is for: none, RLE8, RLE4, bit fields, JPEG and PNG.
    for (compression, depths) in [(0u32, &[1u16, 4, 8, 16, 24, 32][..]), (1, &[8]), (2, &[4]), (3, &[16, 32]), (4, &[]), (5, &[])] {
        for bits in [1, 4, 8, 16, 24, 32] {
            for (planes, height) in [(1u16, 3), (1, -3), (0, 3), (2, 3)] {
                let mut page = dib(9, height, bits);
                page[12..14].copy_from_slice(&planes.to_le_bytes());
                page[16..20].copy_from_slice(&compression.to_le_bytes());
                page[20..24].copy_from_slice(&4u32.to_le_bytes());
                // Run-length rows are stored from the bottom.
                let sound = planes == 1 && depths.contains(&bits) && (height > 0 || !matches!(compression, 1 | 2));
                assert_eq!(dib_len(&page, usize::MAX).is_ok(), sound, "{planes} plane(s), {bits} bits, compression {compression}, {height} rows");
            }
        }
    }
}

#[test]
fn only_a_page_well_over_the_paper_chosen_is_said_to_be_larger() {
    let page = |width, height| bmp(&dib(width, height, 1), (100.0, 100.0)).expect("a BMP");
    let at_100 = (100.0, 100.0);
    // Letter at 100 dpi is 850 by 1100: a driver that kept a legal-length or a wider area, and one stored from its top.
    for kept in [page(850, 1400), page(850, -1400), page(1100, 1100)] {
        assert!(larger(&kept, at_100, Paper::Letter));
        assert!(!larger(&kept, at_100, Paper::Full), "the whole area was asked for");
        assert!(!larger(&kept, (0.0, 0.0), Paper::Letter), "a page of unknown resolution was given a size");
        assert!(!larger(&kept, (200.0, 200.0), Paper::Letter), "the size does not follow the resolution");
    }
    assert!(!larger(&page(864, 1104), at_100, Paper::Letter), "an area rounded up to the driver's steps");
}

#[test]
fn a_scan_fills_in_the_resolution_it_knows_and_says_what_it_does_not() {
    // Letter at 100 dpi is 850 by 1100 pixels. Each page is its height and the resolution its driver reported.
    let (unsaid, said) = ((0.0, 0.0), (100.0, 100.0));
    let scanned = |own_window: bool, pages: &[(i32, (f64, f64))]| {
        let mut scan = TwainScan { own_window, dpi: pages[0].1.0, page_dpi: Vec::new(), files: Vec::new(), ..one_page() };
        for &(height, dpi) in pages {
            scan.page_dpi.push(dpi);
            scan.files.push(("page".into(), bmp(&dib(850, height, 1), dpi).expect("a BMP")));
        }
        name_sizes(&mut scan, Settings::new(Source::Feeder, 100, Colour::Gray, Paper::Letter));
        scan
    };
    let recorded = |scan: &TwainScan| u32_at(&scan.files[0].1, 38);
    // Its window stayed hidden, so an unsaid resolution is the one asked for, in the page's own file too.
    let (hidden, told) = (scanned(false, &[(1100, unsaid)]), scanned(false, &[(1100, said)]));
    assert_eq!((hidden.dpi, &hidden.page_dpi[..]), (said.0, &[said][..]));
    assert_eq!(recorded(&hidden), recorded(&told), "the page's file does not say its resolution");
    assert_eq!((hidden.warning, told.warning), (None, None));
    // It showed its window: a resolution it did not say of one page, or of one axis, stays unknown, which the scan says.
    for missing in [unsaid, (100.0, 0.0), (0.0, 100.0)] {
        let shown = scanned(true, &[(1100, said), (1100, missing)]);
        assert_eq!(shown.page_dpi, [said, missing]);
        assert!(shown.warning.is_some_and(|w| w.contains("resolution")), "{missing:?}");
    }
    // One page of two is longer than the paper.
    let long = scanned(false, &[(1100, said), (1400, said)]);
    assert!(long.warning.is_some_and(|w| w.contains("larger")));
}

#[test]
fn a_twain_range_keeps_unsampled_values_for_automatic_scans() {
    let mut profiles = probe(&mut sheet_feeder());
    let mut glass = profiles.iter().find(|p| p.colours.contains(&Colour::Gray)).unwrap().clone();
    glass.mode = Source::Glass;
    glass.ranges = Arc::default();
    glass.resolutions = vec![500].into();
    profiles.push(glass);
    let caps = Capabilities { model: "scanner".into(), profiles };
    assert!(caps.resolutions(Source::Auto, Colour::Gray).contains(&500));
}

#[test]
fn nominal_a4_fits_and_unreadable_deskew_is_not_off() {
    let mut d = sheet_feeder();
    d.values.insert(ICAP_PHYSICALHEIGHT, Container::One(fix32(297.0 / 25.4)));
    let caps = Capabilities { model: "scanner".into(), profiles: probe(&mut d) };
    let settings = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::A4).with_straightening(false);
    assert!(caps.supports(settings));
    d.unreadable.push(ICAP_AUTOMATICDESKEW);
    assert!(configure(&mut d, settings).is_err());
}

#[test]
fn a_paper_the_area_falls_short_of_only_by_rounding_is_offered_and_scanned_within_the_area() {
    // An A4 scanner whose driver gives 11.69 inches for 297 mm, rounded to a TW_FIX32 or cut down to one (its fraction is
    // the high half), and one that is too short.
    let rounded = fix32(11.69);
    for (length, fits) in [(rounded, true), (rounded - (1 << 16), true), (fix32(11.68), false)] {
        let mut d = sheet_feeder();
        d.values.insert(ICAP_PHYSICALHEIGHT, Container::One(length));
        d.area.1 = from_fix32(length);
        let a4 = Settings::new(Source::Feeder, 200, Colour::Gray, Paper::A4);
        let caps = Capabilities { model: "scanner".into(), profiles: probe(&mut d) };
        assert_eq!(caps.supports(a4), fits, "{} inches", from_fix32(length));
        assert_eq!(configure(&mut d, a4).is_ok(), fits, "{} inches", from_fix32(length));
        assert!(d.requested.unwrap().1 <= from_fix32(length), "a driver may refuse a frame beyond its area");
    }
}

#[test]
fn full_frame_stays_within_the_exact_twain_limits() {
    let mut d = sheet_feeder();
    let h = fix32(297.0 / 25.4);
    d.values.insert(ICAP_PHYSICALHEIGHT, Container::One(h));
    configure(&mut d, Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Full)).unwrap();
    assert_eq!(d.requested.unwrap().1, from_fix32(h));
}

/// How many times this process asked to load the TWAIN manager, on any thread, as a scan loads it on its own. A test
/// that compares it, or that may load the manager, holds [`slot_tests`].
pub(super) static MANAGER_LOADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Taken first by each test that reaches the process's one session slot through the calls an app makes, so that none
/// finds the slot held by another test.
static SLOT_TESTS: Mutex<()> = Mutex::new(());

pub(super) fn slot_tests() -> MutexGuard<'static, ()> {
    SLOT_TESTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A crash marker in a folder of its own, removed with the folder.
fn marker() -> (tempfile::TempDir, DriverMarker) {
    let dir = tempfile::tempdir().unwrap();
    let marker = DriverMarker::at(dir.path().join("twain-in-flight"));
    (dir, marker)
}

/// One page, as a scan that ended well returns it.
fn one_page() -> TwainScan {
    TwainScan {
        files: vec![("page-0001.bmp".into(), vec![1, 2, 3])],
        warning: None,
        dpi: 200.0,
        page_dpi: vec![(200.0, 200.0)],
        deskew: Deskew::NotAsked,
        source: Source::Feeder,
        stop: None,
        failure: None,
        own_window: false,
        stopping: false,
        check: None,
    }
}

#[test]
fn a_left_over_marker_stops_listing_opening_and_scanning_before_the_manager_loads() {
    let _slot = slot_tests();
    // A marker planted as a run that stopped mid-load leaves it; no crash is reproduced.
    let (_dir, marker) = marker();
    std::fs::write(marker.path(), "driver\nOffice feeder\n").unwrap();
    let loads = || MANAGER_LOADS.load(Ordering::Relaxed);
    let before = loads();
    // Startup or background discovery lists the drivers: refused, with the driver named for the person.
    let listing = installed(&marker).err();
    assert_eq!(listing.as_ref().map(ScanError::kind), Some(ErrorKind::ConfirmReload));
    assert!(listing.is_some_and(|e| e.message().contains("Office feeder")), "the person is not told which driver");
    assert_eq!(TwainScanner::open("Office feeder", &marker).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    let capabilities = Capabilities { model: "feeder".into(), profiles: probe(&mut sheet_feeder()) };
    let scanner = TwainScanner {
        name: "Office feeder".into(),
        maker: String::new(),
        key: format!("twain-test-{}", line!()),
        capabilities,
        marker: marker.clone(),
    };
    let job = scanner.prepare(Settings::new(Source::Feeder, 200, Colour::Gray, Paper::Letter)).expect("the driver offers it");
    assert_eq!(job.acquire(|| false, |_| {}).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    assert_eq!(loads(), before, "a call loaded the TWAIN manager past a left-over marker");
    assert_eq!(marker.left_over().unwrap().map(|left| left.load), Some(DriverLoad::Driver("Office feeder".into())), "a refusal cleared the marker");
}

#[test]
fn only_confirming_the_reload_lets_the_next_load_go_ahead() {
    let (_dir, marker) = marker();
    // A load that never ended cleanly, as when the app stopped with the manager loaded.
    let mut flight = marker.begin(&DriverLoad::Listing).unwrap();
    flight.keep();
    drop(flight);
    let shown = marker.left_over().unwrap().expect("the load is left over");
    assert_eq!(shown.load, DriverLoad::Listing);
    // A retry, or the next start, is refused every time until the person agrees.
    for attempt in 0..2 {
        assert_eq!(marker.begin(&DriverLoad::Listing).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload), "attempt {attempt}");
    }
    marker.confirm_reload(&shown).unwrap();
    assert_eq!(marker.left_over().unwrap(), None);
    // A later load of the same kind is left over too, as by another app sharing the marker: the agreement to the
    // first, given again, clears nothing.
    let mut flight = marker.begin(&DriverLoad::Listing).unwrap();
    flight.keep();
    drop(flight);
    let later = marker.left_over().unwrap().expect("the later load is left over");
    assert_eq!(marker.confirm_reload(&shown).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    assert_eq!(marker.left_over().unwrap().as_ref(), Some(&later), "an agreement to an earlier load cleared a later one");
    marker.confirm_reload(&later).unwrap();
    assert_eq!(marker.left_over().unwrap(), None);
    // The agreement does not reach a load in progress, by another app too, nor need a marker that is gone.
    let loading = marker.begin(&DriverLoad::Listing).expect("loading goes ahead once confirmed");
    assert_eq!(marker.confirm_reload(&later).err().map(|e| e.kind()), Some(ErrorKind::Busy));
    drop(loading);
    assert_eq!(marker.left_over().unwrap(), None, "a load that ended cleanly left the marker");
    std::fs::remove_file(marker.path()).unwrap();
    assert_eq!(marker.confirm_reload(&later), Ok(()));
}

#[test]
fn a_marker_that_is_not_text_still_asks_and_can_be_answered() {
    let (_dir, marker) = marker();
    // Bytes no version of this wrote, as a damaged file holds.
    std::fs::write(marker.path(), [0xff, 0xfe, 0x80]).unwrap();
    assert_eq!(marker.begin(&DriverLoad::Listing).err().map(|e| e.kind()), Some(ErrorKind::ConfirmReload));
    let shown = marker.left_over().unwrap().expect("the damaged marker is shown");
    marker.confirm_reload(&shown).unwrap();
    drop(marker.begin(&DriverLoad::Listing).expect("loading goes ahead once confirmed"));
}

#[test]
fn a_load_that_did_not_close_keeps_another_instance_out_until_this_run_ends() {
    let (_dir, marker) = marker();
    let flight = marker.begin(&DriverLoad::Driver("Office feeder".into())).unwrap();
    // The load's session ended still open, as the session of a real load records before its marker ends.
    ffi::record_left_open();
    drop(flight);
    // Another instance of the app shares the marker file and nothing else: a thread of its own stands for it.
    let instance = |marker: &DriverMarker| {
        let marker = marker.clone();
        std::thread::spawn(move || (marker.left_over().unwrap(), marker.begin(&DriverLoad::Listing).err().map(|e| e.kind())))
            .join()
            .expect("the other instance")
    };
    // While this run lives its driver is still loaded: the other instance finds TWAIN in use, not a run that stopped.
    assert_eq!(instance(&marker), (None, Some(ErrorKind::Busy)), "another instance could load TWAIN beside a driver still open");
    // This run still reads its own marker, but cannot answer it: its driver may yet stop the app.
    let shown = marker.left_over().unwrap().expect("this run's own load is left over");
    assert_eq!(marker.confirm_reload(&shown).err().map(|e| e.kind()), Some(ErrorKind::Busy));
    // Once this run has ended, the next one is asked.
    marker::end_run();
    assert_eq!(instance(&marker), (Some(shown), Some(ErrorKind::ConfirmReload)));
}

#[test]
fn the_marker_clears_after_a_clean_cancel_or_close_and_stays_after_a_failed_close() {
    /// Stands for a session that closes cleanly or not.
    struct Closes(bool);
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            if self.0 { Ok(()) } else { Err("TWRC_FAILURE".into()) }
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
    }
    let left_after = |label: &str, closes: bool, result: Result<TwainScan, ScanError>| {
        let (_dir, marker) = marker();
        let key = format!("twain-test-{}-{label}", line!());
        let load = DriverLoad::Driver("Office feeder".into());
        let held =
            Held { session: Closes(closes), marker: marker.begin(&load).unwrap(), lease: guard::lease(&key).unwrap().before_sending(), handle: None };
        let _ = held.run(|_| result);
        marker.left_over().unwrap()
    };
    assert_eq!(left_after("cancel", true, Err(ScanError::cancelled())), None, "a clean cancel left the marker");
    assert_eq!(left_after("close", true, Ok(one_page())), None, "a clean close left the marker");
    assert!(left_after("stuck", false, Ok(one_page())).is_some(), "a driver that did not close cleared the marker");
}

#[test]
fn a_stop_the_driver_did_not_confirm_keeps_the_device_from_other_jobs_until_it_is_checked() {
    /// Stands for a session that closes cleanly or not.
    struct Closes(bool);
    impl Close for Closes {
        fn close(&mut self) -> Result<(), ScanError> {
            if self.0 { Ok(()) } else { Err("TWRC_FAILURE".into()) }
        }
        fn asked_to_enable(&self) -> bool {
            true
        }
    }
    let unconfirmed = || TwainScan { stop: Some(StopOutcome::Unconfirmed), ..one_page() };
    for (label, closes, scan, held_back) in
        [("unconfirmed", true, unconfirmed(), true), ("unclosed", false, one_page(), true), ("clean", true, one_page(), false)]
    {
        let (_dir, marker) = marker();
        // Any route to the device, WIA included, takes the same key's lease.
        let key = format!("twain-test-{}-{label}", line!());
        let held =
            Held { session: Closes(closes), marker: marker.begin(&DriverLoad::Listing).unwrap(), lease: guard::lease(&key).unwrap(), handle: None };
        let scan = held.run(|_| Ok(scan)).expect("the page is kept");
        let next = guard::lease(&key);
        if held_back {
            let check = scan.check_before_retry().expect("the app is asked to check the scanner");
            let refused = next.err().expect("another job is refused");
            assert_eq!(refused.check_before_retry(), Some(check), "{label}");
        } else {
            assert!(scan.check_before_retry().is_none(), "{label}");
            assert!(next.is_ok(), "{label}: a clean job held the device back");
        }
    }
}

#[test]
fn a_manager_that_fails_to_open_clears_the_marker_only_once_it_has_closed() {
    let left_after = |closed: bool| {
        let (_dir, marker) = marker();
        let failed = listed(&marker, || {
            // As the session of a manager that opened and then would not close records.
            if !closed {
                ffi::record_left_open();
            }
            Err("TWAIN 1 manager".into())
        });
        assert!(failed.is_err());
        marker.left_over().unwrap()
    };
    assert_eq!(left_after(true), None, "an ordinary load failure left the marker");
    assert_eq!(left_after(false).map(|left| left.load), Some(DriverLoad::Listing), "a manager that did not close cleared the marker");
}

/// RFC-0137 §2.4.2: where TWAIN is absent, as it may be on CI runners, listing is a typed error and never panics. Where
/// it is installed, listing would load each installed driver, which only the opt-in hardware test does.
#[test]
fn listing_without_the_twain_manager_is_a_typed_error_and_leaves_no_marker() {
    use craft_testkit::skip::{REQUIRED_VAR, skip};
    if ffi::manager_files().any(|file| file.exists()) && !skip("a TWAIN manager is installed; the hardware test lists with it", REQUIRED_VAR) {
        return;
    }
    let _slot = slot_tests();
    let (_dir, marker) = marker();
    assert_eq!(installed(&marker).err().map(|e| e.kind()), Some(ErrorKind::NotInstalled));
    assert_eq!(marker.left_over().unwrap(), None, "a manager that never loaded left the marker");
}

#[test]
fn non_square_dpi_is_kept_per_page_and_written_into_bmp_headers() {
    let p1 = Ok(Transfer::Page { dib: dib_filled(4, 2, 24, 0x11), dpi_x: 300.0, dpi_y: 600.0 });
    let p2 = Ok(Transfer::Page { dib: dib_filled(4, 2, 24, 0x22), dpi_x: 600.0, dpi_y: 300.0 });
    let mut driver = Script { notices: [Notice::Ready].into(), transfers: [p1, p2].into(), pending: [-1, 0].into(), ..Script::default() };
    let scan = run(&mut driver, &|| false, &|_| {}).expect("two pages");
    assert_eq!(scan.page_dpi, [(300.0, 600.0), (600.0, 300.0)]);
    assert_eq!(scan.dpi, scan.page_dpi[0].0, "the scan's resolution is its first page's");
    let ppm_300 = (300.0 / 0.0254_f64).round() as i32;
    let ppm_600 = (600.0 / 0.0254_f64).round() as i32;
    let read_ppm = |file: &[u8]| (i32::from_le_bytes(file[38..42].try_into().unwrap()), i32::from_le_bytes(file[42..46].try_into().unwrap()));
    assert_eq!(read_ppm(&scan.files[0].1), (ppm_300, ppm_600));
    assert_eq!(read_ppm(&scan.files[1].1), (ppm_600, ppm_300));
    // Zero DPI preserves an existing DIB header's pixels-per-metre values.
    let mut existing = dib(4, 2, 24);
    existing[24..28].copy_from_slice(&ppm_300.to_le_bytes());
    existing[28..32].copy_from_slice(&ppm_600.to_le_bytes());
    let preserved = bmp(&existing, (0.0, 0.0)).expect("a BMP");
    assert_eq!(read_ppm(&preserved), (ppm_300, ppm_600));
}

#[test]
fn bi_alphabitfields_dib_is_validated_and_offset_includes_four_masks() {
    let mut raw = vec![0u8; 40];
    raw[0..4].copy_from_slice(&40u32.to_le_bytes());
    raw[4..8].copy_from_slice(&2i32.to_le_bytes());
    raw[8..12].copy_from_slice(&1i32.to_le_bytes());
    raw[12..14].copy_from_slice(&1u16.to_le_bytes());
    raw[14..16].copy_from_slice(&32u16.to_le_bytes());
    raw[16..20].copy_from_slice(&6u32.to_le_bytes());
    // Four 32-bit colour masks (RGBA) followed by two 32-bit pixels.
    raw.extend_from_slice(&[0xAA; 16]);
    raw.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(dib_len(&raw, usize::MAX), Ok(64));
    let file = bmp(&raw, (300.0, 300.0)).expect("a BMP");
    assert_eq!(u32_at(&file, 10), Some(14 + 40 + 16), "pixel offset skips header and four masks");
    assert_eq!(&file[70..], &[1, 2, 3, 4, 5, 6, 7, 8]);
}

#[test]
fn checkstatus_that_keeps_requested_capability_value_is_accepted() {
    // A driver that answers TWRC_CHECKSTATUS (Ok(false)) when settings already hold the requested value.
    let mut matching = sheet_feeder();
    matching.values.extend([
        (ICAP_XFERMECH, Container::One(TWSX_NATIVE)),
        (ICAP_UNITS, Container::One(TWUN_INCHES)),
        (CAP_XFERCOUNT, Container::One(u32::from(u16::MAX))),
        (ICAP_PIXELTYPE, Container::One(pixel_type(Colour::Gray))),
    ]);
    matching.accepts = |cap, value| match cap {
        ICAP_XFERMECH | ICAP_UNITS | CAP_XFERCOUNT | ICAP_PIXELTYPE => Some(false),
        CAP_FEEDERENABLED => Some(value == 1),
        CAP_DUPLEXENABLED => None,
        _ => Some(true),
    };
    assert!(probe(&mut matching).iter().any(|p| p.mode == Source::Feeder && p.colours.contains(&Colour::Gray)));
    assert!(configure(&mut matching, feeder_scan()).is_ok(), "unchanged TWRC_CHECKSTATUS values should be accepted");
    // When MSG_GETCURRENT reads back a different value than requested, configure still refuses it.
    let refused = configure(&mut matching, Settings::new(Source::Feeder, 200, Colour::Colour, Paper::Letter));
    assert!(refused.is_err_and(|e| e.kind() == ErrorKind::Unsupported), "a changed TWRC_CHECKSTATUS value must be refused");
}
