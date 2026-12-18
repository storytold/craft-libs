//! The Character controls' typed clamps (PhotoCraft #17864): a value typed into the size, leading, tracking, scale or
//! baseline shift field outside its range commits the nearest limit, and comes back as
//! `CharacterControlsOutput::out_of_range` in the pass it committed, for the host to word as an alert. With
//! `fine_point_sizes`, size and leading shown in points go down to 0.01 pt; shown in another unit, or without the
//! option, they keep 0.1 pt. In-range values set with no report.
//!
//! The expected limits are the measured ones from the issue, not the controls' own constants. Typed values stay
//! integers: the field's number reader follows the env's regional separators, which this file does not pin.

use std::cell::RefCell;
use std::rc::Rc;

use craft_text::ui::DocUnit;
use craft_text::ui::character::{CharacterChange, CharacterControls, CharacterValues, Leading};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, vec2};

/// The values every trial starts from: each measured field holds an in-range value.
fn values() -> CharacterValues {
    CharacterValues {
        size: Some(18.0),
        leading: Some(Leading::Fixed(36.0)),
        tracking: Some(0.0),
        vertical_scale: Some(100.0),
        horizontal_scale: Some(100.0),
        baseline_shift: Some(0.0),
        ..CharacterValues::default()
    }
}

/// What the controls reported over a run: every change value, and every clamp report.
#[derive(Default)]
struct Seen {
    changes: Vec<CharacterChange>,
    reports: Vec<RangeAlert>,
}

/// Shows the Character controls with fine sizes `fine`, size in `unit` and leading in `leading_unit`, collecting what
/// they report.
fn controls(fine: bool, unit: DocUnit, leading_unit: DocUnit, seen: &Rc<RefCell<Seen>>) -> Fixture {
    let seen = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let values = values();
        let out = CharacterControls::new("Character", &values, &[], &[]).fine_point_sizes(fine).unit(unit).leading_unit(leading_unit).show(ui);
        let mut seen = seen.borrow_mut();
        seen.changes.extend(out.edits.iter().filter_map(|edit| edit.value().cloned()));
        seen.reports.extend(out.out_of_range);
    });
    fixture.room(vec2(402.0, 800.0));
    fixture
}

/// Select all in the field named `field` and type `text`, committing with Enter.
fn type_into(fixture: &mut Fixture, field: &str, text: &str) {
    let found = fixture.by_label(field).unwrap_or_else(|| panic!("the {field} field is shown"));
    fixture.click(&found).idle(2);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text(text);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(4);
}

/// The last change of the same kind as `like` among `changes`: what the field left the value at.
fn last_like(changes: &[CharacterChange], like: &CharacterChange) -> Option<CharacterChange> {
    changes.iter().rev().find(|change| std::mem::discriminant(*change) == std::mem::discriminant(like)).cloned()
}

/// The size or leading a change carries, in points.
fn points(change: &CharacterChange) -> Option<f64> {
    match change {
        CharacterChange::Size(size) => Some(f64::from(*size)),
        CharacterChange::Leading(Leading::Fixed(leading)) => Some(f64::from(*leading)),
        _ => None,
    }
}

#[trial]
fn a_value_typed_outside_a_measured_range_commits_the_nearest_limit_and_is_reported_once() {
    // (field, typed, the change the measured reference makes)
    let cases = [
        ("Font size", "2000", CharacterChange::Size(1296.0)),
        ("Font size", "0", CharacterChange::Size(0.01)),
        ("Font size", "-5", CharacterChange::Size(0.01)),
        ("Leading", "0", CharacterChange::Leading(Leading::Fixed(0.01))),
        ("Leading", "6000", CharacterChange::Leading(Leading::Fixed(5000.0))),
        ("Tracking", "-2000", CharacterChange::Tracking(-1000.0)),
        ("Tracking", "20000", CharacterChange::Tracking(10000.0)),
        ("Vertical scale", "5000", CharacterChange::VerticalScale(1000.0)),
        ("Horizontal scale", "5000", CharacterChange::HorizontalScale(1000.0)),
        ("Baseline shift", "9000", CharacterChange::BaselineShift(1296.0)),
        ("Baseline shift", "-9000", CharacterChange::BaselineShift(-1296.0)),
    ];
    for (field, typed, expected) in cases {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let mut fixture = controls(true, DocUnit::points(), DocUnit::points(), &seen);
        fixture.idle(10);
        type_into(&mut fixture, field, typed);
        let seen = seen.borrow();
        assert_eq!(last_like(&seen.changes, &expected), Some(expected.clone()), "{field} {typed}: the nearest limit is kept: {:?}", seen.changes);
        assert_eq!(seen.reports.len(), 1, "{field} {typed}: one report, in the pass it committed: {:?}", seen.reports);
        let report = &seen.reports[0];
        let typed_number: f64 = typed.parse().expect("an integer");
        assert_eq!(report.typed, typed_number, "{field} {typed}: the report carries the typed value");
        assert!(report.range.contains(&report.kept), "{field} {typed}: the kept value is inside the reported range: {report:?}");
        assert!(!report.range.contains(&report.typed), "{field} {typed}: the typed value is outside the reported range: {report:?}");
        let nearest = if report.typed < *report.range.start() { *report.range.start() } else { *report.range.end() };
        assert!((report.kept - nearest).abs() < 1e-9, "{field} {typed}: the kept value is the nearest end of the range: {report:?}");
    }
}

#[trial]
fn in_range_values_set_without_a_report() {
    let cases = [
        ("Font size", "64", CharacterChange::Size(64.0)),
        ("Font size", "1296", CharacterChange::Size(1296.0)),
        ("Leading", "24", CharacterChange::Leading(Leading::Fixed(24.0))),
        ("Tracking", "50", CharacterChange::Tracking(50.0)),
        ("Vertical scale", "150", CharacterChange::VerticalScale(150.0)),
        ("Baseline shift", "12", CharacterChange::BaselineShift(12.0)),
    ];
    for (field, typed, expected) in cases {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let mut fixture = controls(true, DocUnit::points(), DocUnit::points(), &seen);
        fixture.idle(10);
        type_into(&mut fixture, field, typed);
        let seen = seen.borrow();
        assert_eq!(last_like(&seen.changes, &expected), Some(expected.clone()), "{field} {typed}: set as typed: {:?}", seen.changes);
        assert!(seen.reports.is_empty(), "{field} {typed}: no report, no alert: {:?}", seen.reports);
    }
}

/// The reported minimum of the fine size field, written at the decimals the report names, is a nonzero number that is
/// not below the range: a host that words the report shows the 0.01 pt limit, not 0.
#[trial]
fn the_fine_size_report_names_its_minimum_at_decimals_that_keep_it() {
    let seen = Rc::new(RefCell::new(Seen::default()));
    let mut fixture = controls(true, DocUnit::points(), DocUnit::points(), &seen);
    fixture.idle(10);
    type_into(&mut fixture, "Font size", "0");
    let seen = seen.borrow();
    let [report] = seen.reports.as_slice() else { panic!("one report: {:?}", seen.reports) };
    assert_eq!(report.unit_kind, Some(UnitKind::Points), "the report names the unit the field shows");
    let places = *report.decimals.end();
    assert_eq!(report.decimals, places..=places, "both ends are named at one count of decimals");
    let scale = 10f64.powi(places as i32);
    let start = *report.range.start();
    let shown_min = (start * scale).round() / scale;
    assert!(shown_min > 0.0, "the minimum does not write as 0 at {places} decimals: {start}");
    assert!(shown_min >= start * (1.0 - 1e-9), "the written minimum ({shown_min}) is not below the range it names ({start})");
    assert!(!report.whole, "the minimum is a fraction, so a message built on this report does not say whole numbers");
}

/// Without `fine_point_sizes`, size and leading keep the 0.1 pt minimum every other host has today; the clamp is still
/// reported.
#[trial]
fn without_fine_sizes_size_and_leading_keep_their_tenth_point_minimum() {
    for field in ["Font size", "Leading"] {
        let seen = Rc::new(RefCell::new(Seen::default()));
        let mut fixture = controls(false, DocUnit::points(), DocUnit::points(), &seen);
        fixture.idle(10);
        type_into(&mut fixture, field, "0");
        let seen = seen.borrow();
        let kept: Vec<f64> = seen.changes.iter().filter_map(points).collect();
        let last = kept.last().copied().unwrap_or_else(|| panic!("{field}: a change: {:?}", seen.changes));
        assert!((last - 0.1).abs() < 1e-6, "{field}: the 0.1 pt minimum is kept without the option: {kept:?}");
        assert_eq!(seen.reports.len(), 1, "{field}: the clamp is reported: {:?}", seen.reports);
    }
}

/// `end` written at `places` decimals.
fn written(end: f64, places: usize) -> f64 {
    let scale = 10f64.powi(places as i32);
    (end * scale).round() / scale
}

/// With `fine_point_sizes`, size and leading shown in another unit keep today's 0.1 pt minimum (the reference was not
/// measured in those units), and their report writes both ends as nonzero numbers inside the range. Pixels at 150 ppi
/// make both ends of the leading range repeating fractions (0.2083... and 10416.66... px), which one shared count of
/// decimals has to keep inside together.
#[trial]
fn fine_sizes_keep_the_tenth_point_minimum_outside_points() {
    let units =
        [(UnitKind::Pixels, 72.0), (UnitKind::Pixels, 150.0), (UnitKind::Centimetres, 72.0), (UnitKind::Inches, 72.0), (UnitKind::Millimetres, 72.0)];
    for (kind, pixels_per_inch) in units {
        let unit = DocUnit::new(kind, pixels_per_inch);
        for field in ["Font size", "Leading"] {
            let seen = Rc::new(RefCell::new(Seen::default()));
            let mut fixture = controls(true, unit, unit, &seen);
            fixture.idle(10);
            type_into(&mut fixture, field, "0");
            let seen = seen.borrow();
            let kept: Vec<f64> = seen.changes.iter().filter_map(points).collect();
            let last = kept.last().copied().unwrap_or_else(|| panic!("{kind:?} at {pixels_per_inch} ppi, {field}: a change: {:?}", seen.changes));
            // The kept value is the 0.1 pt minimum itself; what the unit's display writes of it is not what is kept.
            assert!((last - 0.1).abs() < 1e-6, "{kind:?} at {pixels_per_inch} ppi, {field}: 0.1 pt stays the minimum: {kept:?}");
            assert_eq!(seen.reports.len(), 1, "{kind:?} at {pixels_per_inch} ppi, {field}: the clamp is reported: {:?}", seen.reports);
            let report = &seen.reports[0];
            assert_eq!(report.unit_kind, Some(kind), "{kind:?} at {pixels_per_inch} ppi, {field}: in the unit the field shows");
            let places = *report.decimals.end();
            assert_eq!(report.decimals, places..=places, "{kind:?} at {pixels_per_inch} ppi, {field}: both ends are named at one count of decimals");
            assert!(
                !report.whole,
                "{kind:?} at {pixels_per_inch} ppi, {field}: an end is a fraction, so the report is not whole numbers: {report:?}"
            );
            for (end, low) in [(*report.range.start(), true), (*report.range.end(), false)] {
                let text = written(end, places);
                let slack = end.abs() * 1e-9;
                assert!(text > 0.0, "{kind:?} at {pixels_per_inch} ppi, {field}: the end {end} does not write as 0 at {places} decimals: {report:?}");
                let inside = if low { text >= end - slack } else { text <= end + slack };
                assert!(
                    inside,
                    "{kind:?} at {pixels_per_inch} ppi, {field}: the end {end} written as {text} at {places} decimals is outside the range: {report:?}"
                );
            }
        }
    }
}
