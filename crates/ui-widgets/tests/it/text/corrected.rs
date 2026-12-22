//! A binding whose check puts another value in place of the typed one (`Validity::Fix`): the text stays as typed, the
//! value is the corrected one, and the edit's end shows it.

use craft_behavior::{CancelReason, EditEvent, EditPolicy, Mixed, PartRef};
use craft_ui::contract::{Bind, Entry, MemoProps, Role, Show as _, Validity};
use craft_ui::form::SliderField;
use craft_ui::pickers::UnitSelect;
use craft_ui::runtime::edit::cancel_all;
use craft_ui::runtime::env::{Message, UnitKind};
use craft_ui::testing::focus::{key_release, set_value};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::wheel_lines;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{ChipField, NumberField, NumberPick, TextField};
use egui::{Event, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What a check puts in place of a value.
#[derive(Clone, Copy, Debug, PartialEq, MemoProps)]
enum Check {
    /// The nearest multiple of five.
    Fives,
    /// At most 100.
    Capped,
    /// One more: it accepts no result of its own.
    Next,
    /// At most 100, and 100 itself is refused.
    Taken,
}

fn fives(value: f64) -> f64 {
    (value / 5.0).round() * 5.0
}

fn verdict(check: &Check, value: &f64) -> Validity<f64> {
    let fixed = match check {
        Check::Taken if *value == 100.0 => return Validity::Refuse(Message::new("Taken")),
        Check::Fives => fives(*value),
        Check::Capped | Check::Taken => value.min(100.0),
        Check::Next => value + 1.0,
    };
    if fixed == *value { Validity::Ok } else { Validity::Fix(fixed) }
}

fn field_verdict(check: &Check, value: &Option<f64>) -> Validity<Option<f64>> {
    match value.map(|value| verdict(check, &value)) {
        Some(Validity::Fix(fixed)) => Validity::Fix(Some(fixed)),
        Some(Validity::Refuse(message)) => Validity::Refuse(message),
        _ => Validity::Ok,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    Bound,
    /// The app owns the value and applies the reported edits.
    Given,
    /// As `Given`, mixed until an edit lands.
    Mixed,
    /// The field keeps its own value, 10 at first.
    Kept,
    /// The binding is written at the commit.
    OnCommit,
    /// The field applies typed text at the commit or before a step.
    Waits,
    SliderField,
    UnitSelect,
}

#[derive(Clone, Copy, Debug)]
enum Do {
    /// One character per frame.
    Type(&'static str),
    Press(Key),
    SelectAll,
    Wheel(f32),
    /// The pointer and the keys rest until a wheel run ends.
    Rest,
    /// The app sets the value.
    App(f64),
    /// The binding's check changes.
    Checks(Check),
    /// The app cancels every running edit.
    CancelAll,
    /// A screen reader sets the value.
    Reader(f64),
}

struct Rig {
    fixture: Fixture,
    value: Rc<Cell<f64>>,
    check: Rc<Cell<Check>>,
    events: Rc<RefCell<Vec<EditEvent<f64>>>>,
    /// The stop of the field, once it had the focus.
    field: Option<(egui::Id, Option<PartRef>)>,
}

impl Rig {
    /// The control over a value, with a field after it for Tab to go to.
    fn new(control: Control) -> Rig {
        let value = Rc::new(Cell::new(10.0));
        let check = Rc::new(Cell::new(Check::Fives));
        let events = Rc::new(RefCell::new(Vec::new()));
        let (held, log, checks) = (value.clone(), events.clone(), check.clone());
        let mut fixture = Fixture::new(move |ui| {
            let (mut number, mut log) = (held.get(), log.borrow_mut());
            if control == Control::SliderField {
                let bind = Bind::bound(&mut number).check_with(checks.get(), verdict);
                let out = SliderField::new("Size", bind, 0.0..=1000.0).select_on_focus().show(ui);
                log.extend(out.edit.events.iter().cloned());
                held.set(number);
            } else {
                let mut now = Some(number);
                let bind = match control {
                    Control::Given => Bind::given(now),
                    Control::Mixed if log.iter().all(|event: &EditEvent<f64>| event.landed().is_none()) => Bind::given(Mixed::Mixed),
                    Control::Mixed => Bind::given(now),
                    Control::Kept => Bind::kept().reset(now),
                    Control::OnCommit => Bind::bound(&mut now).policy(EditPolicy::OnCommit),
                    _ => Bind::bound(&mut now),
                };
                let bind = bind.check_with(checks.get(), field_verdict);
                let edit = if control == Control::UnitSelect {
                    let units = [Entry::new(UnitKind::Pixels, "Pixels")];
                    UnitSelect::new("Size", bind, Bind::given(UnitKind::Pixels), &units).show(ui).edit
                } else {
                    NumberField::new("Size", bind).commit_typed(control == Control::Waits).select_on_focus().show(ui).edit
                };
                let edit = edit.map(|value| value.unwrap_or(f64::NAN));
                log.extend(edit.events.iter().cloned());
                match edit.events.iter().rev().find_map(EditEvent::landed) {
                    Some(landed) if matches!(control, Control::Given | Control::Mixed | Control::Kept) => held.set(*landed),
                    _ => held.set(now.unwrap_or(f64::NAN)),
                }
            }
            TextField::new("Next", Bind::given(String::new())).show(ui);
        });
        fixture.settle();
        Rig { fixture, value, check, events, field: None }
    }

    /// Ends the edit before and starts over `start`: the field focused, its text selected, the pointer over it.
    fn start(&mut self, check: Check, start: f64) {
        self.fixture.frame(vec![key_press(Escape, Modifiers::NONE)]);
        self.check.set(check);
        self.value.set(start);
        // The wheel gesture ends too: the rest of one whose run Escape cancelled does nothing.
        self.fixture.advance(1.0).frame(vec![key_release(Escape, Modifiers::NONE)]);
        if self.field.is_none() || self.fixture.focused_stop() != self.field {
            let at = self.fixture.by_role(Role::SPIN_BUTTON).first().expect("the field").rect.center();
            self.fixture.click_at(at);
            self.field = self.fixture.focused_stop();
        }
        self.fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), key_release(Key::A, Modifiers::COMMAND)]);
        self.events.borrow_mut().clear();
    }

    /// Does `act`, then shows one more frame, in which a dropped text would show.
    fn act(&mut self, act: Do) {
        let field = self.field.expect("the field has the focus").0;
        match act {
            Type(text) => {
                for c in text.chars() {
                    self.fixture.frame(vec![Event::Text(c.into())]).frame(Vec::new());
                }
            }
            SelectAll => {
                self.fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), key_release(Key::A, Modifiers::COMMAND)]);
            }
            // A press of a key that is still down is a repeat, which Escape ignores.
            Press(key) => {
                self.fixture.frame(vec![key_press(key, Modifiers::NONE)]).frame(vec![key_release(key, Modifiers::NONE)]);
            }
            Wheel(lines) => {
                self.fixture.frame(vec![wheel_lines(lines)]);
            }
            Rest => {
                self.fixture.advance(1.0).frame(Vec::new());
            }
            App(value) => {
                self.value.set(value);
                self.fixture.frame(Vec::new());
            }
            Checks(check) => {
                self.check.set(check);
                self.fixture.frame(Vec::new());
            }
            CancelAll => cancel_all(self.fixture.ctx(), CancelReason::Escape),
            Reader(value) => {
                self.fixture.frame(vec![set_value(field, value)]);
            }
        }
        self.fixture.frame(Vec::new());
    }

    /// The text painted in the field.
    fn text(&self) -> String {
        let rect = self.fixture.by_role(Role::SPIN_BUTTON).first().expect("the field").rect;
        self.fixture.texts().iter().filter(|run| rect.contains_rect(run.rect)).map(|run| run.text.as_str()).collect()
    }
}

/// An edit over a start value: what is done, and the text and the value after each.
type Row = (&'static str, Check, f64, &'static [(Do, &'static str, f64)]);

/// Runs `rows` on `control` and names every one that goes another way.
fn run(control: Control, rows: &[Row]) {
    let mut rig = Rig::new(control);
    let mut wrong = Vec::new();
    for (name, check, start, acts) in rows {
        rig.start(*check, *start);
        for (act, text, value) in *acts {
            rig.act(*act);
            let got = (rig.text(), rig.value.get());
            if got != ((*text).to_owned(), *value) {
                wrong.push(format!("{control:?}, {name}: after {act:?} {got:?}, not {:?}", (text, value)));
                break;
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

use Check::{Capped, Fives, Next, Taken};
use Do::{App, CancelAll, Checks, Press, Reader, Rest, SelectAll, Type, Wheel};
use Key::{ArrowDown, Backspace, Enter, Escape, Tab};

const ENTER: Row = ("Enter", Fives, 10.0, &[(Type("4"), "4", 5.0), (Type("2"), "42", 40.0), (Press(Enter), "40", 40.0)]);
const APP: Row = ("the app's own change", Fives, 10.0, &[(Type("42"), "42", 40.0), (App(80.0), "80", 80.0), (Press(Enter), "80", 80.0)]);
const STEP: Row = ("a key step", Capped, 10.0, &[(Type("150"), "150", 100.0), (Press(ArrowDown), "99", 99.0)]);
const READER: Row =
    ("a screen reader's equal value", Fives, 10.0, &[(Type("42"), "42", 40.0), (Reader(40.0), "40", 40.0), (Press(Escape), "40", 40.0)]);
const ONE_MORE: Row =
    ("a check that accepts no result of its own", Next, 10.0, &[(Type("4"), "4", 5.0), (Type("2"), "42", 43.0), (Press(Enter), "43", 43.0)]);
const WHEEL_ONCE: Row = ("a wheel run with that check", Next, 10.0, &[(Wheel(1.0), "12", 12.0), (Rest, "12", 12.0)]);
const TAKEN: Row = ("corrected to a value that is refused as typed", Taken, 10.0, &[(Type("150"), "150", 100.0), (Press(Enter), "100", 100.0)]);

/// The text stands while it is typed, and each way to end the edit shows the value.
#[trial]
fn typed_text_stays_over_a_corrected_value() {
    run(
        Control::Bound,
        &[
            ENTER,
            ONE_MORE,
            TAKEN,
            ("Escape", Fives, 10.0, &[(Type("42"), "42", 40.0), (Press(Escape), "10", 10.0)]),
            ("leaving the field", Fives, 10.0, &[(Type("42"), "42", 40.0), (Press(Tab), "40", 40.0)]),
        ],
    );
}

/// The text also stands where the correction gives the value the field had, and where the field is emptied.
#[trial]
fn typed_text_stays_over_an_unchanged_value() {
    run(
        Control::Bound,
        &[
            ("corrected to the old value", Fives, 5.0, &[(Type("4"), "4", 5.0), (Type("2"), "42", 40.0), (Press(Enter), "40", 40.0)]),
            ("ending on the old value", Fives, 40.0, &[(Type("42"), "42", 40.0), (Press(Enter), "40", 40.0)]),
            ("the same number typed again", Fives, 10.0, &[(Type("42"), "42", 40.0), (Type("."), "42.", 40.0), (Press(Enter), "40", 40.0)]),
            ("emptied", Fives, 10.0, &[(Type("4"), "4", 5.0), (Press(Backspace), "", 10.0), (Type("7"), "7", 5.0), (Press(Escape), "10", 10.0)]),
            ("emptied over a value the check corrects", Fives, 12.0, &[(Type("4"), "4", 5.0), (Press(Backspace), "", 10.0), (Type("7"), "7", 5.0)]),
        ],
    );
}

/// An edit that is not typing ends the typing and shows its value, and Escape does not take it back.
#[trial]
fn another_edit_ends_typing_over_a_corrected_value() {
    run(
        Control::Bound,
        &[
            APP,
            STEP,
            READER,
            ("a screen reader's value", Fives, 10.0, &[(Type("42"), "42", 40.0), (Reader(77.0), "75", 75.0)]),
            ("a wheel step", Capped, 10.0, &[(Type("150"), "150", 100.0), (Wheel(-1.0), "99", 99.0)]),
            WHEEL_ONCE,
            // From 40 the wheel steps to the typed 41, which is corrected again.
            ("a wheel step to the typed number", Fives, 10.0, &[(Type("41"), "41", 40.0), (Wheel(1.0), "40", 40.0)]),
            ("every edit cancelled", Fives, 40.0, &[(Type("42"), "42", 40.0), (CancelAll, "40", 40.0)]),
        ],
    );
}

/// What only ends a gesture, or changes the check, leaves the typed text.
#[trial]
fn typed_text_outlasts_a_wheel_run_and_a_new_check() {
    run(
        Control::Bound,
        &[
            (
                "typed in a wheel run",
                Capped,
                10.0,
                &[(Wheel(1.0), "11", 11.0), (SelectAll, "11", 11.0), (Type("150"), "150", 100.0), (Rest, "150", 100.0), (Type("0"), "1500", 100.0)],
            ),
            ("another check", Fives, 10.0, &[(Type("42"), "42", 40.0), (Checks(Capped), "42", 40.0), (Type("."), "42.", 42.0)]),
        ],
    );
}

#[trial]
fn a_field_the_app_applies_keeps_the_typed_text() {
    run(Control::Given, &[ENTER, APP, STEP, READER, ONE_MORE]);
}

#[trial]
fn a_slider_field_keeps_the_typed_text() {
    run(Control::SliderField, &[ENTER, APP, STEP, ONE_MORE, WHEEL_ONCE, TAKEN]);
}

#[trial]
fn a_unit_select_keeps_the_typed_text() {
    run(Control::UnitSelect, &[ENTER, APP, STEP, ONE_MORE, WHEEL_ONCE, TAKEN]);
}

/// The other bindings, and the fields whose typed text waits for the commit.
#[trial]
fn typed_text_stays_on_every_binding() {
    let typed: Row = ("typed", Fives, 10.0, &[(Type("4"), "4", 5.0), (Type("2"), "42", 40.0), (Press(Enter), "40", 40.0)]);
    let waits: Row = ("waits", Fives, 10.0, &[(Type("42"), "42", 10.0), (Press(Enter), "40", 40.0)]);
    let stepped: Row = ("stepped", Capped, 10.0, &[(Type("150"), "150", 10.0), (Press(ArrowDown), "99", 99.0)]);
    run(Control::Kept, &[typed]);
    run(Control::Mixed, &[waits]);
    run(Control::OnCommit, &[waits]);
    run(Control::Waits, &[waits, stepped]);
}

/// Typing that is corrected is one edit, from the value before it to the corrected one, so Undo takes it back in one step.
#[trial]
fn corrected_typing_is_one_edit() {
    for control in [Control::Bound, Control::Given, Control::SliderField, Control::UnitSelect] {
        let mut rig = Rig::new(control);
        rig.start(Fives, 10.0);
        rig.act(Do::Type("42"));
        rig.act(Do::Press(Key::Enter));
        let events = rig.events.borrow();
        let begins = events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
        let ends: Vec<_> = events.iter().filter(|event| !matches!(event, EditEvent::Begin { .. } | EditEvent::Update { .. })).collect();
        let one = matches!(ends[..], [EditEvent::Commit { before: Mixed::Same(before), after, .. }] if (*before, *after) == (10.0, 40.0));
        assert!(begins == 1 && one, "{control:?}: {events:?}");
    }
}

/// A plain text field follows the same rule.
#[trial]
fn a_text_field_keeps_the_typed_text_over_a_corrected_value() {
    let value = Rc::new(RefCell::new(String::new()));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut code = held.borrow_mut();
        let bind = Bind::bound(&mut *code).check(|text: &String| {
            let fixed = text.trim().to_uppercase();
            if fixed == *text { Validity::Ok } else { Validity::Fix(fixed) }
        });
        TextField::new("Code", bind).show(ui);
    });
    fixture.settle();
    let at = fixture.by_label("Code").expect("the field").rect.center();
    fixture.click_at(at).settle();
    let shown = |fixture: &Fixture| fixture.by_label("Code").and_then(|field| fixture.tree().value_of(field.node).map(str::to_owned));
    for (typed, text, corrected) in [("a", "a", "A"), (" ", "a ", "A"), ("b", "a b", "A B")] {
        fixture.frame(vec![Event::Text(typed.into())]).settle();
        assert_eq!((shown(&fixture).as_deref(), value.borrow().as_str()), (Some(text), corrected));
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!((shown(&fixture).as_deref(), value.borrow().as_str()), (Some("A B"), "A B"));
}

/// A check that does not accept its own result is applied once to what is typed, and the text stays.
#[trial]
fn a_check_in_two_stages_runs_once_and_keeps_the_text() {
    let value = Rc::new(RefCell::new(String::new()));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut code = held.borrow_mut();
        let bind = Bind::bound(&mut *code).check(|text: &String| {
            if text.trim() != text {
                Validity::Fix(text.trim().to_owned())
            } else if text.to_uppercase() != *text {
                Validity::Fix(text.to_uppercase())
            } else {
                Validity::Ok
            }
        });
        TextField::new("Code", bind).show(ui);
    });
    fixture.settle();
    let at = fixture.by_label("Code").expect("the field").rect.center();
    fixture.click_at(at).settle();
    for typed in [" ", "a"] {
        fixture.frame(vec![Event::Text(typed.into())]).settle();
    }
    let node = fixture.by_label("Code").expect("the field").node;
    assert_eq!((fixture.tree().value_of(node), value.borrow().as_str()), (Some(" a"), "a"));
}

/// A preset equal to the corrected value replaces the typed text: the pick is no typing.
#[trial]
fn picking_the_corrected_value_shows_it() {
    let value = Rc::new(Cell::new(Some(10.0)));
    let held = value.clone();
    let presets = [Entry::new(NumberPick::Number(40.0), "Forty")];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let bind = Bind::bound(&mut now).check(|value: &Option<f64>| match value.map(fives) {
            fixed if fixed == *value => Validity::Ok,
            fixed => Validity::Fix(fixed),
        });
        NumberField::new("Size", bind).presets(&presets).show(ui);
        held.set(now);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("42").settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let rect = fixture.by_role(Role::SPIN_BUTTON).first().expect("the field").rect;
    let text: String = fixture.texts().iter().filter(|run| rect.contains_rect(run.rect)).map(|run| run.text.as_str()).collect();
    assert_eq!((text.as_str(), value.get()), ("40", Some(40.0)));
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(40.0), "Escape does not take back the pick");
}

/// Text a separator commits goes through the check as any commit does, and typing goes on after it.
#[trial]
fn a_separator_commits_the_corrected_value() {
    let chips = Rc::new(RefCell::new(Vec::new()));
    let held = chips.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut chips = held.borrow_mut();
        let bind = Bind::bound(&mut *chips).check(|chips: &Vec<String>| {
            let fixed: Vec<String> = chips.iter().map(|chip| chip.to_uppercase()).collect();
            if fixed == *chips { Validity::Ok } else { Validity::Fix(fixed) }
        });
        ChipField::new("Tags", bind).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).type_text("ab,").settle();
    assert_eq!(*chips.borrow(), ["AB"]);
    fixture.type_text("cd").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*chips.borrow(), ["AB", "CD"]);
}

/// A keystroke past the range is reported also while the check holds the value where it was.
#[trial]
fn typing_past_the_range_is_reported_over_a_corrected_value() {
    let alerts = Rc::new(Cell::new(0));
    let (seen, value) = (alerts.clone(), Cell::new(Some(10.0)));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = value.get();
        let bind = Bind::bound(&mut now).check_with(Capped, field_verdict);
        let out = NumberField::new("Size", bind).range(0.0..=1000.0).show(ui);
        seen.set(seen.get() + usize::from(out.live_out_of_range.is_some()));
        value.set(now);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).key(Key::A, Modifiers::COMMAND).type_text("500");
    assert_eq!(alerts.get(), 0);
    fixture.type_text("0");
    assert_eq!(alerts.get(), 1);
}
