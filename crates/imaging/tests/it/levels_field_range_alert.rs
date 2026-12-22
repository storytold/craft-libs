//! A value typed outside a Levels field's range: the editor and the panel tell the host which field held it and to
//! which range, and stay silent for everything that is not a typed commit.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{
    Levels, LevelsEditor, LevelsOutputs, LevelsPanel, LevelsPart, LevelsRangeAlert, LevelsWords, ToneChannels, ToneSpace,
};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

/// A host whose numbers are written as in `en-US`, so a field's text doesn't follow the region of the machine that
/// runs the trial.
fn decimal_point() -> Arc<Host> {
    let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
    assert!(problems.is_empty(), "{problems:?}");
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())
}

/// A Levels editor under trial: the levels it holds and every range report it made, in order.
struct Trial {
    fixture: Fixture,
    state: Rc<RefCell<Levels>>,
    alerts: Rc<RefCell<Vec<LevelsRangeAlert>>>,
}

/// A Levels editor over `start`.
fn editor(start: Levels) -> Trial {
    let state = Rc::new(RefCell::new(start));
    let alerts = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&alerts));
    let mut fixture = Fixture::new(move |ui| {
        let shown = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).show(ui);
        seen.borrow_mut().extend(shown.out_of_range);
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();
    Trial { fixture, state, alerts }
}

/// Types `text` over the field named `label` and commits it with `commit`.
fn type_in(fixture: &mut Fixture, label: &str, text: &str, commit: Key) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(text).key(commit, Modifiers::NONE).settle();
}

/// The value of `part` in `levels`.
fn value_of(levels: &Levels, part: LevelsPart) -> f64 {
    match part {
        LevelsPart::InBlack => levels.in_black,
        LevelsPart::Gamma => levels.gamma,
        LevelsPart::InWhite => levels.in_white,
        LevelsPart::OutBlack => levels.out_black,
        _ => levels.out_white,
    }
}

/// Each of the five fields reports a value typed past its range once, on the commit, with the range in effect then:
/// an input end's range stops two levels short of the other input end, the gamma's is its own, the outputs' the full
/// range. The levels hold the nearest value, as they did before. The ranges are the ones measured in the reference
/// application (storytold/photocraft#25733).
#[trial]
fn a_value_typed_past_a_fields_range_is_reported_with_the_field_and_the_range_then() {
    let words = LevelsWords::default();
    let cases = [
        (Levels::new(0.0, 1.0, 244.0, 0.0, 255.0), LevelsPart::InBlack, &words.in_black, "300", 0.0..=242.0, true),
        (Levels::new(0.0, 1.0, 255.0, 0.0, 255.0), LevelsPart::InBlack, &words.in_black, "300", 0.0..=253.0, true),
        (Levels::new(0.0, 1.0, 255.0, 0.0, 255.0), LevelsPart::Gamma, &words.gamma, "20", 0.01..=9.99, false),
        (Levels::new(253.0, 1.0, 255.0, 0.0, 255.0), LevelsPart::InWhite, &words.in_white, "3", 255.0..=255.0, true),
        (Levels::new(0.0, 1.0, 255.0, 0.0, 255.0), LevelsPart::OutBlack, &words.out_black, "-5", 0.0..=255.0, true),
        (Levels::new(0.0, 1.0, 255.0, 0.0, 255.0), LevelsPart::OutWhite, &words.out_white, "300", 0.0..=255.0, true),
    ];
    for commit in [Key::Tab, Key::Enter] {
        for (start, part, label, text, range, whole) in cases.clone() {
            let Trial { mut fixture, state, alerts } = editor(start);
            type_in(&mut fixture, label.as_str(), text, commit);
            let alerts = alerts.borrow();
            assert_eq!(alerts.len(), 1, "{part:?} {text} ({commit:?}): one report, in the pass the text commits: {alerts:?}");
            let report = &alerts[0];
            let typed: f64 = text.parse().expect("the case types a number");
            assert_eq!(report.part, part, "{text}: the report names its field");
            assert_eq!(report.alert.range, range, "{part:?} {text}: the range in effect when the text committed");
            assert_eq!(report.alert.typed, typed, "{part:?}: the number typed");
            assert!(!range.contains(&typed) && range.contains(&report.alert.kept), "{part:?} {text}: kept inside the range: {report:?}");
            assert_eq!(report.alert.whole, whole, "{part:?}: a level is asked for as a whole number, the gamma is not");
            assert_eq!(value_of(&state.borrow(), part), report.alert.kept, "{part:?} {text}: the levels hold the value kept");
            let nearest = if typed > *range.end() { *range.end() } else { *range.start() };
            assert_eq!(report.alert.kept, nearest, "{part:?} {text}: the nearest end of the range is kept");
            let field = fixture.by_label(label.as_str()).expect("the field is still shown");
            assert_eq!(report.field.value(), field.node.raw(), "{part:?}: the report carries its field's id");
        }
    }
}

/// Nothing but a typed commit past the range reports: a value typed inside the range, an output black typed above the
/// output white (it inverts), arrow keys held at a field's end and a thumb dragged past the end of its travel all
/// stop where they did before, silently.
#[trial]
fn typed_values_in_range_arrow_keys_and_thumb_drags_report_nothing() {
    let words = LevelsWords::default();
    let start = Levels::new(10.0, 1.0, 244.0, 0.0, 200.0);
    let Trial { mut fixture, state, alerts } = editor(start);

    type_in(&mut fixture, words.in_black.as_str(), "242", Key::Tab);
    assert_eq!(state.borrow().in_black, 242.0, "the last value of the range is taken as typed");
    type_in(&mut fixture, words.out_black.as_str(), "230", Key::Tab);
    assert!(state.borrow().out_black > state.borrow().out_white, "an output black above the output white inverts");
    assert!(alerts.borrow().is_empty(), "typed values inside the range report nothing: {:?}", alerts.borrow());

    // Arrow keys past both ends of a field's range.
    let field = fixture.by_label(words.in_black.as_str()).expect("the input black field");
    fixture.click(&field);
    for _ in 0..4 {
        fixture.key(Key::ArrowUp, Modifiers::NONE);
    }
    fixture.settle();
    assert_eq!(state.borrow().in_black, 242.0, "Up at the end of the range stays there");
    let field = fixture.by_label(words.out_white.as_str()).expect("the output white field");
    fixture.click(&field);
    for _ in 0..60 {
        fixture.key(Key::ArrowUp, Modifiers::NONE);
    }
    fixture.settle();
    assert_eq!(state.borrow().out_white, 255.0, "Up steps the output white to the end of its range and stops");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert!(alerts.borrow().is_empty(), "arrow keys report nothing: {:?}", alerts.borrow());

    // Thumbs dragged past the ends of their travel. The input black starts clear of the input white, so each drag
    // takes its own thumb and has room to move: to the start of the range, to the gap, to the start of the range.
    type_in(&mut fixture, words.in_black.as_str(), "100", Key::Tab);
    for (row, thumb, part, by) in [
        (&words.input, &words.in_black, LevelsPart::InBlack, -2000.0),
        (&words.input, &words.in_white, LevelsPart::InWhite, -2000.0),
        (&words.output, &words.out_black, LevelsPart::OutBlack, -2000.0),
    ] {
        let before = value_of(&state.borrow(), part);
        let name = format!("{}, {}", row.as_str(), thumb.as_str());
        let handle = fixture.by_label(&name).unwrap_or_else(|| panic!("the {name} thumb"));
        fixture.drag(&handle, Vec2::new(by, 0.0)).settle();
        assert!(value_of(&state.borrow(), part) != before, "the drag moves the {name} thumb: {:?}", state.borrow());
    }
    let levels = *state.borrow();
    assert!(levels.in_white - levels.in_black >= 2.0, "the input ends stop two levels apart: {levels:?}");
    assert!(alerts.borrow().is_empty(), "thumb drags report nothing: {:?}", alerts.borrow());
}

/// Outputs that keep their sides report the range the other output leaves on the side each is on, upright or inverted,
/// and the value reported as kept is the one the levels hold. A value past the other output but inside the full range
/// is held and reported too.
#[trial]
fn kept_side_outputs_report_the_range_the_other_output_leaves() {
    let words = LevelsWords::default();
    for (out_black, out_white) in [(60.0, 200.0), (200.0, 60.0)] {
        for (part, label, other) in [(LevelsPart::OutBlack, &words.out_black, out_white), (LevelsPart::OutWhite, &words.out_white, out_black)] {
            let own = if part == LevelsPart::OutBlack { out_black } else { out_white };
            // Past the other output: beyond the full range, and inside it.
            let beyond = if own < other { "300" } else { "-5" };
            let across = if own < other { other + 30.0 } else { other - 30.0 };
            for text in [beyond.to_owned(), across.to_string()] {
                let state = Rc::new(RefCell::new(Levels::new(0.0, 1.0, 255.0, out_black, out_white)));
                let alerts = Rc::new(RefCell::new(Vec::<LevelsRangeAlert>::new()));
                let (held, seen) = (Rc::clone(&state), Rc::clone(&alerts));
                let mut fixture = Fixture::new(move |ui| {
                    let shown = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).outputs(LevelsOutputs::KeepSides).show(ui);
                    seen.borrow_mut().extend(shown.out_of_range);
                });
                fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
                fixture.settle();

                type_in(&mut fixture, label.as_str(), &text, Key::Enter);
                let alerts = alerts.borrow();
                assert_eq!(alerts.len(), 1, "{part:?} {text} ({out_black}, {out_white}): one report: {alerts:?}");
                let report = &alerts[0];
                let levels = *state.borrow();
                assert_eq!(report.part, part);
                assert_eq!(value_of(&levels, part), report.alert.kept, "{part:?} {text}: the levels hold the value reported as kept: {levels:?}");
                assert!(report.alert.range.contains(&own) && !report.alert.range.contains(&other), "{part:?}: the range is on its side: {report:?}");
                assert_eq!(levels.out_black > levels.out_white, out_black > out_white, "{part:?} {text}: the pair keeps its sides: {levels:?}");
                assert!((report.alert.kept - other).abs() < (own - other).abs(), "{part:?} {text}: held towards the other output: {report:?}");
            }
        }
    }
}

/// The Levels panel passes the shown channel's report on, with the channel it is for.
#[trial]
fn the_panel_passes_the_report_on_for_the_shown_channel() {
    let words = LevelsWords::default();
    let channels = ToneChannels::of(ToneSpace::Rgb, false);
    let state = Rc::new(RefCell::new(vec![Levels::new(0.0, 1.0, 244.0, 0.0, 255.0); 4]));
    let alerts = Rc::new(RefCell::new(Vec::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&alerts));
    let mut fixture = Fixture::new(move |ui| {
        let shown = LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), channels.clone()).show(ui);
        seen.borrow_mut().extend(shown.out_of_range.map(|alert| (shown.channel, alert)));
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();

    type_in(&mut fixture, words.in_black.as_str(), "300", Key::Tab);
    let alerts = alerts.borrow();
    assert_eq!(alerts.len(), 1, "one report: {alerts:?}");
    let (channel, report) = &alerts[0];
    assert_eq!(report.part, LevelsPart::InBlack);
    assert_eq!(report.alert.range, 0.0..=242.0, "the range the shown channel's input white leaves");
    assert_eq!(state.borrow()[*channel].in_black, report.alert.kept, "the reported channel holds the value kept");
}

/// On a channel other than the first, a value typed past the range and held to the number the field already has makes
/// no edit, and the panel still reports it with that channel.
#[trial]
fn the_panel_reports_a_commit_without_an_edit_with_its_channel() {
    let words = LevelsWords::default();
    let channels = ToneChannels::of(ToneSpace::Rgb, false);
    let mut start = vec![Levels::new(0.0, 1.0, 244.0, 0.0, 255.0); 4];
    start[2] = Levels::new(198.0, 1.0, 200.0, 0.0, 255.0);
    let state = Rc::new(RefCell::new(start.clone()));
    let picked = Rc::new(RefCell::new(2usize));
    let reports = Rc::new(RefCell::new(Vec::new()));
    let (held, chosen, seen) = (Rc::clone(&state), Rc::clone(&picked), Rc::clone(&reports));
    let mut fixture = Fixture::new(move |ui| {
        let mut channel = chosen.borrow_mut();
        let shown = LevelsPanel::new("Levels", Bind::bound(&mut *held.borrow_mut()), channels.clone()).channel(Bind::bound(&mut *channel)).show(ui);
        seen.borrow_mut().push((shown.channel, shown.edit.is_empty(), shown.out_of_range));
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();

    type_in(&mut fixture, words.in_black.as_str(), "300", Key::Tab);
    let reports = reports.borrow();
    let alerts: Vec<_> = reports.iter().filter_map(|(channel, quiet, alert)| alert.as_ref().map(|alert| (*channel, *quiet, alert))).collect();
    assert_eq!(alerts.len(), 1, "one report: {alerts:?}");
    let (channel, quiet, report) = alerts[0];
    assert!(quiet, "the value held is the one the field had, so the commit makes no edit: {report:?}");
    assert_eq!(channel, 2, "the report names the channel shown: {report:?}");
    assert_eq!(report.alert.range, 0.0..=198.0, "the range that channel's input white leaves");
    assert_eq!(*state.borrow(), start, "no channel changes");
}

/// The rows put a level on their step and keep the outputs' sides from where each is drawn, so the report follows them:
/// next to an end off the step the levels may hold a whole level past the field's bound, and an output stored past the
/// end of the range bounds the other output from the end it is drawn at, on the side the stored pair gives it (an
/// inverted pair stored past the end is drawn with both outputs at the end). A value held to the off-step number the
/// field already has makes no edit, and the levels keep that number. The value reported as kept is the one the levels
/// hold either way.
#[trial]
fn the_kept_value_and_range_follow_the_step_and_the_drawn_outputs() {
    let words = LevelsWords::default();
    let cases = [
        (Levels::new(100.5, 1.0, 255.0, 0.0, 255.0), LevelsPart::InWhite, &words.in_white, "3"),
        (Levels::new(0.0, 1.0, 255.0, 100.5, 200.0), LevelsPart::OutWhite, &words.out_white, "-5"),
        (Levels::new(0.0, 1.0, 255.0, 0.0, 300.0), LevelsPart::OutBlack, &words.out_black, "254"),
        (Levels::new(0.0, 1.0, 255.0, 300.0, 280.0), LevelsPart::OutWhite, &words.out_white, "300"),
        (Levels::new(100.5, 1.0, 102.5, 0.0, 255.0), LevelsPart::InWhite, &words.in_white, "3"),
        (Levels::new(0.0, 1.0, 255.0, 100.5, 102.5), LevelsPart::OutWhite, &words.out_white, "3"),
    ];
    for (start, part, label, text) in cases {
        let state = Rc::new(RefCell::new(start));
        let alerts = Rc::new(RefCell::new(Vec::<LevelsRangeAlert>::new()));
        let (held, seen) = (Rc::clone(&state), Rc::clone(&alerts));
        let mut fixture = Fixture::new(move |ui| {
            let shown = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).outputs(LevelsOutputs::KeepSides).show(ui);
            seen.borrow_mut().extend(shown.out_of_range);
        });
        fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
        fixture.settle();

        type_in(&mut fixture, label.as_str(), text, Key::Enter);
        let alerts = alerts.borrow();
        assert_eq!(alerts.len(), 1, "{part:?} {text} ({start:?}): one report: {alerts:?}");
        let report = &alerts[0];
        let levels = *state.borrow();
        assert_eq!(report.part, part);
        assert_eq!(value_of(&levels, part), report.alert.kept, "{part:?} {text}: the levels hold the value reported as kept: {levels:?}");
        assert!(report.alert.range.contains(&report.alert.kept), "{part:?} {text}: the kept value is inside the range: {report:?}");
        let typed: f64 = text.parse().expect("the case types a number");
        assert!(!report.alert.range.contains(&typed), "{part:?} {text}: a value the levels do not take is outside the range: {report:?}");
        if matches!(part, LevelsPart::OutBlack | LevelsPart::OutWhite) {
            // The output keeps the gap to the other one exactly, as a value typed inside the full range does, even
            // where that leaves it off the step.
            let near = if typed < *report.alert.range.start() { *report.alert.range.start() } else { *report.alert.range.end() };
            assert_eq!(value_of(&levels, part), near, "{part:?} {text}: the output stops at the range end next to the value typed: {levels:?}");
        }
    }
}

/// An output field under kept sides takes values up to the gap to the other output, also where that gap leaves its
/// end off the step: Down arrows in the output white reach the gap to an output black off the step and stay there, as
/// they did when the field took the full range.
#[trial]
fn arrow_keys_reach_an_output_gap_off_the_step() {
    let words = LevelsWords::default();
    let state = Rc::new(RefCell::new(Levels::new(0.0, 1.0, 255.0, 100.5, 103.0)));
    let held = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut())).outputs(LevelsOutputs::KeepSides).show(ui);
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();

    let field = fixture.by_label(words.out_white.as_str()).expect("the output white field");
    fixture.click(&field);
    for _ in 0..3 {
        fixture.key(Key::ArrowDown, Modifiers::NONE);
    }
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let levels = *state.borrow();
    assert!(levels.out_white < 103.0, "Down moves the output white: {levels:?}");
    assert_eq!(levels.out_white - levels.out_black, 2.0, "Down stops at the gap to the output black: {levels:?}");
}

/// A value typed past the gap to the other output, on a step whose stops start at the range's start, keeps the output
/// at the gap: the end of the field's range next to the value typed, not a stop of the row short of it.
#[trial]
fn a_value_typed_past_the_output_gap_stops_at_the_gap_on_a_coarse_step() {
    let words = LevelsWords::default();
    let state = Rc::new(RefCell::new(Levels::new(2.0, 1.0, 252.0, 22.0, 105.0)));
    let alerts = Rc::new(RefCell::new(Vec::<LevelsRangeAlert>::new()));
    let (held, seen) = (Rc::clone(&state), Rc::clone(&alerts));
    let mut fixture = Fixture::new(move |ui| {
        let shown = LevelsEditor::new("Levels", Bind::bound(&mut *held.borrow_mut()))
            .range(2.0..=252.0)
            .step(10.0)
            .outputs(LevelsOutputs::KeepSides)
            .show(ui);
        seen.borrow_mut().extend(shown.out_of_range);
    });
    fixture.host(decimal_point()).room(Vec2::new(800.0, 600.0));
    fixture.settle();

    type_in(&mut fixture, words.out_black.as_str(), "86", Key::Enter);
    let alerts = alerts.borrow();
    assert_eq!(alerts.len(), 1, "one report: {alerts:?}");
    let report = &alerts[0];
    let levels = *state.borrow();
    assert_eq!(report.part, LevelsPart::OutBlack);
    assert!(*report.alert.range.end() < 86.0, "86 is past the gap to the output white: {report:?}");
    assert_eq!(levels.out_black, *report.alert.range.end(), "the output black stops at the gap: {levels:?}");
    assert_eq!(levels.out_black, report.alert.kept, "the levels hold the value reported as kept: {report:?}");
}
