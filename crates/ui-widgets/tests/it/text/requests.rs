//! Past requests for number field options, written as an app would write them instead. The app's code, up to "Trials",
//! uses public items only and no option the request itself added.
//!
//! The requests by their number here: 42, 43, 45: craft-libs#4278; 92: designcraft#4206; 233: craft-libs#5715; 441:
//! craft-libs#4301; 735: craft-libs#4789; 736: craft-libs#6933; 739: craft-libs#9032; 742: craft-libs#3321; 921:
//! craft-libs#7965; 734: craft-libs#7732; 980: craft-libs#10286.

use super::hooks::{focused, press, shown_text, turned, typed};
use craft_behavior::{Intent, NavMove, TextCx, ValueText};
use craft_ui::contract::{
    Bind, Change, EditCause, EditReply, Entry, HookProps as _, InputReply, MemoProps, Props as _, Show as _, input_for_app, select_text,
};
use craft_ui::runtime::env::{EnvValue, Overrides, UnitKind, with_env};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberLook, NumberPick, NumberPrecision, NumberValue, NumberWheelSteps, PresetClick};
use egui::{Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// 42: a click on a font size's text opens its list and selects the number, so typing replaces it.
fn font_size(ui: &mut egui::Ui, value: &mut Option<f64>, sizes: &[Entry<NumberPick>]) {
    // Made anew in each pass, so it says whether the hook saw a click in this one.
    let clicked = Arc::new(AtomicBool::new(false));
    let note = clicked.clone();
    let out = NumberField::new("Size", Bind::bound(value)).presets(sizes).id_salt("size").before_input(move |input| match input.intent {
        Intent::Activate => {
            note.store(true, Ordering::Relaxed);
            InputReply::Instead(Intent::Open)
        }
        _ => InputReply::Control,
    });
    let out = out.show(ui);
    if clicked.load(Ordering::Relaxed) {
        select_text(&out.edit.response);
    }
}

/// 43: inches take the inch mark.
static INCH_MARK: ValueText = ValueText::new("app.inch-mark", |text, cx| cx.read(&text.replace('\u{2033}', "in")), |value, cx| cx.write(value))
    .unit(|unit, cx| if UnitKind::of(cx) == Some(UnitKind::Inches) { "\u{2033}".into() } else { unit.into() });

/// 45: whole percentages, and at most two decimals for other units.
static ROUNDED: ValueText = ValueText::new("app.rounded", |text, cx| cx.read(text), |value, cx| cx.write(value))
    .decimals(|cx| Some(if UnitKind::of(cx) == Some(UnitKind::Percent) { 0..=0 } else { 0..=2 }));

/// 92: picas and points, "1p6", and ciceros the same way, "2c6".
static PICAS: ValueText =
    ValueText::new("app.picas", |text, cx| read_twelfths(text, 'p', cx), |value, _| write_twelfths(value, 'p')).unit(|_, _| String::new());
static CICEROS: ValueText =
    ValueText::new("app.ciceros", |text, cx| read_twelfths(text, 'c', cx), |value, _| write_twelfths(value, 'c')).unit(|_, _| String::new());

fn read_twelfths(text: &str, mark: char, cx: &TextCx<'_>) -> Option<f64> {
    let part = |text: &str| if text.trim().is_empty() { Some(0.0) } else { cx.read(text) };
    match text.split_once(mark) {
        Some((whole, points)) if !points.starts_with(char::is_alphabetic) => Some(part(whole)? + part(points)? / 12.0),
        _ => cx.read(text),
    }
}

fn write_twelfths(value: f64, mark: char) -> String {
    let points = (value.abs() * 12.0 * 1000.0).round() / 1000.0;
    let sign = if value < 0.0 { "-" } else { "" };
    format!("{sign}{}{mark}{}", (points / 12.0).floor(), points % 12.0)
}

/// 233: a space before a percent or degree sign.
static SPACED_SIGNS: ValueText = ValueText::new("app.spaced-signs", |text, cx| cx.read(text), |value, cx| cx.write(value))
    .unit(|unit, _| if unit == "%" || unit == "\u{b0}" { format!(" {unit}") } else { unit.into() });

/// 735: "+7" is seven, not seven more.
static ABSOLUTE_PLUS: ValueText = ValueText::new("app.absolute-plus", read_signed, |value, cx| cx.write(value));

fn read_signed(text: &str, cx: &TextCx<'_>) -> Option<f64> {
    cx.read(text.strip_prefix('+').unwrap_or(text))
}

/// 739: a plus sign from 1 upward, as the shown number reads.
static PLUS_FROM_ONE: ValueText = ValueText::new("app.plus-from-one", read_signed, |value, cx| {
    let text = cx.write(value);
    if cx.read(&text).is_some_and(|shown| shown >= 1.0) { format!("+{text}") } else { text }
});

/// 43, 45 and 233 for every field of the app that may be empty; the other value types take the same line.
static INCH_MARKS: Change<NumberField<'static, Option<f64>>> = NumberField::change("app.inch-marks", |field, _| field.value_text(&INCH_MARK));
static ALL_ROUNDED: Change<NumberField<'static, Option<f64>>> = NumberField::change("app.all-rounded", |field, _| field.value_text(&ROUNDED));
static SIGNS_SPACED: Change<NumberField<'static, Option<f64>>> = NumberField::change("app.signs-spaced", |field, _| field.value_text(&SPACED_SIGNS));

/// 441: the user's choice that Enter in a number field stays in it, for every number field of the app.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
struct EnterStays(bool);

const fn enter_stays<V: NumberValue + 'static>() -> Change<NumberField<'static, V>> {
    NumberField::change("app.enter-stays", |field, cx| {
        if !cx.env.get::<EnterStays>().0 {
            return field;
        }
        field.before_input(|input| if matches!(input.intent, Intent::Submit) { InputReply::ControlOnly } else { InputReply::Control })
    })
}

static ENTER_STAYS: Change<NumberField<'static, Option<f64>>> = enter_stays();
static ENTER_STAYS_F64: Change<NumberField<'static, f64>> = enter_stays();
static ENTER_STAYS_F32: Change<NumberField<'static, f32>> = enter_stays();

fn app_root(over: &mut Overrides, stays: bool) {
    over.values.set(EnterStays(stays));
    over.change(&ENTER_STAYS).change(&ENTER_STAYS_F64).change(&ENTER_STAYS_F32);
}

/// 736: a whole-only field takes no typed decimal separator.
fn pages(value: Bind<'_, Option<f64>>) -> NumberField<'_> {
    NumberField::new("Pages", value).whole_only(true).before_input(|input| match input.intent {
        Intent::Text(text) if matches!(&**text, "." | "," | "\u{66b}") => InputReply::App,
        _ => InputReply::Control,
    })
}

/// 734: Up and Down step the typed draft to the next whole percentage and select it, so typing replaces it.
fn opacity(ui: &mut egui::Ui, value: &mut Option<f64>) {
    let over_blank = Arc::new(AtomicBool::new(false));
    let note = over_blank.clone();
    let field = layer_opacity(Bind::bound(value)).before_input(move |input| match input.intent {
        Intent::Move(NavMove::Up | NavMove::Down, _) => {
            note.store(input.draft.is_some_and(|draft| draft.trim().is_empty()), Ordering::Relaxed);
            InputReply::App
        }
        _ => InputReply::Control,
    });
    let out = field.show(ui);
    for taken in input_for_app(&out.edit.response) {
        // A typed number is the value already. Typed text that is no number left the last one.
        let from = if over_blank.load(Ordering::Relaxed) { 0.0 } else { value.unwrap_or(0.0) };
        let next = if matches!(taken, Intent::Move(NavMove::Up, _)) { (from + 1.0).floor() } else { (from - 1.0).ceil() };
        *value = Some(next.clamp(0.0, 100.0));
        select_text(&out.edit.response);
    }
}

fn layer_opacity(value: Bind<'_, Option<f64>>) -> NumberField<'_> {
    NumberField::new("Size", value).unit_kind(UnitKind::Percent).range(0.0..=100.0).step(1.0).popup_slider(0.0..=100.0).id_salt("size")
}

/// 742: the app hears of typed text that a commit refused. No hook: `EditResponse::rejected` says it.
fn width(value: Bind<'_, Option<f64>>) -> NumberField<'_> {
    NumberField::new("Size", value).cancel_rejected_submit()
}

// With the two further additions.

/// 921: refused text stays in the field, marked invalid.
fn duration(value: Bind<'_, Option<f64>>) -> NumberField<'_> {
    NumberField::new("Size", value).text_options(|text| text.keeps_rejected = true)
}

/// 980: a wheel notch lands on a multiple of the field's step, for every number field of the app.
const fn wheel_on_steps<V: NumberValue + 'static>() -> Change<NumberField<'static, V>> {
    NumberField::change("app.wheel-on-steps", |field, _| {
        field.before_edit(|edit| {
            let numbers = (edit.new.number(), edit.old.and_then(NumberValue::number));
            let (EditCause::Wheel, Some(step), (Some(new), Some(old))) = (edit.cause, edit.step, numbers) else { return EditReply::Accept };
            let steps = if new > old { (new / step + 1e-9).floor() } else { (new / step - 1e-9).ceil() };
            let landed = (steps * step * 1e9).round() / 1e9;
            // The end of the range may lie between two steps.
            if (landed - old) * (new - old) > 0.0 { EditReply::Use(V::of_number(landed)) } else { EditReply::Accept }
        })
    })
}

static WHEEL_ON_STEPS: Change<NumberField<'static, Option<f64>>> = wheel_on_steps();

// Trials.

/// Each click opens the list and typing replaces the number, as with the option: the first click, and one while the
/// field is still in edit.
#[trial]
fn r42_a_click_opens_the_list_and_typing_replaces_the_number() {
    for own in [true, false] {
        let value = Rc::new(Cell::new(Some(10.0)));
        let held = value.clone();
        let sizes = vec![Entry::new(NumberPick::Number(12.0), "12 px"), Entry::new(NumberPick::Number(24.0), "24 px")];
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            if own {
                font_size(ui, &mut now, &sizes);
            } else {
                NumberField::new("Size", Bind::bound(&mut now)).presets(&sizes).preset_click(PresetClick::OpensList).id_salt("size").show(ui);
            }
            held.set(now);
        });
        fixture.settle();
        let at = fixture.by_label("Size").expect("the field").rect.left_center() + egui::vec2(12.0, 0.0);
        for (keys, expected) in [(["3", "0"], 30.0), (["4", "5"], 45.0)] {
            fixture.click_at(at).settle();
            assert!(fixture.by_label("12 px").is_some(), "own: {own}, before {expected}");
            for key in keys {
                fixture.frame(typed(key)).settle();
            }
            assert_eq!(value.get(), Some(expected), "own: {own}");
            fixture.key(Key::Escape, Modifiers::NONE).settle();
            assert!(fixture.by_label("12 px").is_none(), "own: {own}, Escape closes the list");
            assert_eq!(value.get(), Some(expected), "own: {own}, and leaves the typing open");
        }
    }
}

/// The painted text of each field of a small panel, with `change` over it.
fn panel_texts(change: Option<&'static Change<NumberField<'static, Option<f64>>>>, look: NumberLook) -> Vec<String> {
    const FIELDS: [&str; 5] = ["Inches", "Percent", "Decibels", "Degrees", "Own"];
    let mut fixture = Fixture::new(move |ui| {
        let set = |over: &mut Overrides| {
            over.values.set(look);
            if let Some(change) = change {
                over.change(change);
            }
        };
        with_env(ui, set, |ui| {
            for name in FIELDS {
                let field = NumberField::new(name, Bind::given(Some(12.345))).id_salt(name);
                let field = match name {
                    "Inches" => field.unit_kind(UnitKind::Inches),
                    "Percent" => field.unit_kind(UnitKind::Percent),
                    "Decibels" => field.unit("dB"),
                    "Degrees" => field.unit_kind(UnitKind::Degrees),
                    _ => field.unit_kind(UnitKind::Points).fixed_decimals(3),
                };
                field.show(ui);
            }
        });
    });
    fixture.settle();
    let texts = fixture.texts();
    let text_in = |rect: egui::Rect| texts.iter().filter(|run| rect.contains_rect(run.rect)).map(|run| run.text.clone()).collect();
    FIELDS.map(|name| text_in(fixture.by_label(name).expect(name).rect)).to_vec()
}

#[trial]
fn r43_r45_r233_an_areas_text_changes_the_fields_it_means() {
    for look in [NumberLook::Centred, NumberLook::Inline] {
        let plain = panel_texts(None, look);
        let marked = panel_texts(Some(&INCH_MARKS), look);
        let rounded = panel_texts(Some(&ALL_ROUNDED), look);
        let spaced = panel_texts(Some(&SIGNS_SPACED), look);
        assert!(marked[0].ends_with('\u{2033}'), "{marked:?}");
        assert_eq!(marked[1..], plain[1..]);
        assert!(rounded[1].starts_with("12") && !rounded[1].contains('.'), "{rounded:?}");
        assert!(["12.35", "12.34"].iter().any(|text| rounded[0].starts_with(text) && rounded[2].starts_with(text)), "{rounded:?}");
        assert_eq!(rounded[4], plain[4], "a field with decimals of its own keeps them");
        assert_eq!((&spaced[0], &spaced[2], &spaced[4]), (&plain[0], &plain[2], &plain[4]));
        if look == NumberLook::Inline {
            assert!(spaced[1].ends_with(" %") && spaced[3].ends_with(" \u{b0}"), "{spaced:?}");
        }
    }
}

#[trial]
fn r43_a_typed_inch_mark_reads() {
    let (mut fixture, value) = focused(1.0, |field| field.unit_kind(UnitKind::Inches).value_text(&INCH_MARK));
    fixture.frame(typed("2.5\u{2033}"));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!(value.get(), Some(2.5));
}

/// What a trial does to a field.
type Act<'a> = &'a dyn Fn(&mut Fixture);

/// The value and the text after `act` on a field over 12, by the app's text or by the option craft-libs#4278 added.
fn over_twelve(own: bool, kind: UnitKind, act: Act<'_>) -> (Option<f64>, String) {
    let value = Rc::new(Cell::new(Some(12.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let set = |over: &mut Overrides| {
            if own {
                over.change(&ALL_ROUNDED);
            } else {
                over.values.set(NumberPrecision::Hundredths);
            }
        };
        with_env(ui, set, |ui| NumberField::new("Size", Bind::bound(&mut now)).select_on_focus().unit_kind(kind).id_salt("size").show(ui));
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(vec![moved(at.rect.center())]);
    act(&mut fixture);
    fixture.settle();
    (value.get(), shown_text(&mut fixture))
}

/// A step changes what the text shows: Alt steps a whole percentage by one and a length by a tenth. The option does the
/// same but for the wheel with Alt over a percentage, which it lets leave 12.1 under "12%".
#[trial]
fn r45_a_step_never_leaves_what_the_text_hides() {
    let alt_up = |fixture: &mut Fixture| _ = fixture.key(Key::ArrowUp, Modifiers::ALT);
    let alt_wheel = |fixture: &mut Fixture| _ = fixture.hold(Modifiers::ALT).frame(vec![turned(1.0, Modifiers::ALT)]);
    let up = |fixture: &mut Fixture| _ = fixture.key(Key::ArrowUp, Modifiers::NONE);
    let typed_text = |fixture: &mut Fixture| _ = fixture.frame(typed("7.256")).frame(press(Key::Enter));
    let acts: [(&str, Act<'_>); 4] = [("Alt+Up", &alt_up), ("Alt and the wheel", &alt_wheel), ("Up", &up), ("typing", &typed_text)];
    for kind in [UnitKind::Percent, UnitKind::Inches] {
        for (name, act) in acts {
            let own = over_twelve(true, kind, act);
            if name.starts_with("Alt") && kind == UnitKind::Percent {
                assert_eq!(own, (Some(13.0), "13%".to_owned()), "{name}");
            } else {
                assert_eq!(own, over_twelve(false, kind, act), "{name}, {kind:?}");
            }
            if name == "typing" {
                assert_eq!(own.0, Some(7.256), "a typed value keeps its decimals, {kind:?}");
            }
        }
    }
}

#[trial]
fn r92_twelfths_read_and_write() {
    for (text, start, expected) in [(&PICAS, "2p0", "1p6"), (&CICEROS, "2c0", "1c6")] {
        let (mut fixture, value) = focused(2.0, move |field| field.unit_kind(UnitKind::Picas).value_text(text));
        assert_eq!(shown_text(&mut fixture), start);
        fixture.frame(typed(expected));
        fixture.frame(press(Key::Enter));
        fixture.settle();
        assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(1.5), expected));
    }
}

#[trial]
fn r735_r739_a_plus_sets_the_number_as_it_is_typed() {
    for text in [&ABSOLUTE_PLUS, &PLUS_FROM_ONE] {
        let (mut fixture, value) = focused(10.0, move |field| field.value_text(text));
        fixture.frame(typed("+"));
        fixture.frame(typed("7"));
        fixture.settle();
        assert_eq!(value.get(), Some(7.0), "{text:?}, before Enter");
        fixture.frame(press(Key::Enter));
        fixture.settle();
        assert_eq!(value.get(), Some(7.0), "{text:?}");
    }
    let (mut fixture, value) = focused(10.0, |field| field);
    fixture.frame(typed("+7"));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!(value.get(), Some(17.0), "without the text a plus adds");
}

#[trial]
fn r739_a_plus_shows_from_one_upward() {
    for (value, expected) in [(0.5, "0.50"), (0.999, "+1.00"), (1.0, "+1.00"), (12.0, "+12.00"), (-3.0, "-3.00"), (0.0, "0.00")] {
        let mut fixture = Fixture::new(move |ui| {
            NumberField::new("Size", Bind::given(Some(value))).fixed_decimals(2).value_text(&PLUS_FROM_ONE).id_salt("size").show(ui);
        });
        fixture.settle();
        assert_eq!(shown_text(&mut fixture).replace('\u{2212}', "-"), expected);
    }
}

#[trial]
fn r441_the_preference_holds_for_each_value_type() {
    for stays in [false, true] {
        let submits = Rc::new(Cell::new(0));
        let heard = submits.clone();
        let mut fixture = Fixture::new(move |ui| {
            with_env(
                ui,
                |over| app_root(over, stays),
                |ui| {
                    NumberField::new("A", Bind::given(Some(1.0))).id_salt("a").show(ui);
                    NumberField::named("B", Bind::given(1.0_f64)).id_salt("b").show(ui);
                    NumberField::named("C", Bind::given(1.0_f32)).id_salt("c").show(ui);
                },
            );
            if craft_ui::testing::focus::take_submit(ui.ctx()) {
                heard.set(heard.get() + 1);
            }
        });
        fixture.settle();
        for name in ["A", "B", "C"] {
            submits.set(0);
            let at = fixture.by_label(name).expect(name);
            fixture.click(&at).settle();
            fixture.frame(press(Key::Enter));
            fixture.settle();
            assert_eq!(submits.get() > 0, !stays, "{name}, stays: {stays}");
        }
    }
}

#[trial]
fn r736_a_typed_separator_never_reaches_the_text() {
    let value = Rc::new(Cell::new(Some(10.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        pages(Bind::bound(&mut now)).select_on_focus().show(ui);
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Pages").expect("the field");
    fixture.click(&at).settle();
    for key in ["3", ".", ",", "6"] {
        fixture.frame(typed(key));
    }
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!(value.get(), Some(36.0));
}

/// Up and Down over a typed number, a blank and text that is no number: the value and the text they leave match the
/// option craft-libs#7732 added, and the next digit replaces the number.
#[trial]
fn r734_up_and_down_step_the_typed_draft() {
    for (draft, key) in [("33.6", Key::ArrowUp), ("33.6", Key::ArrowDown), ("", Key::ArrowUp), ("abc", Key::ArrowUp), ("9", Key::ArrowUp)] {
        let [own, option] = [true, false].map(|own| {
            let value = Rc::new(Cell::new(Some(51.0)));
            let held = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.get();
                if own {
                    opacity(ui, &mut now);
                } else {
                    layer_opacity(Bind::bound(&mut now)).step_from_typed().show(ui);
                }
                held.set(now);
            });
            fixture.settle();
            let at = fixture.by_label("Size").expect("the field");
            fixture.click(&at).key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
            if !draft.is_empty() {
                fixture.frame(typed(draft)).settle();
            }
            fixture.key(key, Modifiers::NONE).settle();
            let stepped = (value.get(), shown_text(&mut fixture));
            fixture.frame(typed("4")).settle();
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(value.get(), Some(4.0), "over {draft:?}, own: {own}: typing replaces the number");
            stepped
        });
        assert_eq!(own, option, "over {draft:?}, {key:?}");
    }
}

/// Types text that is no number into a field over 10, then sends `end`: how often it was reported as refused, whether
/// it is still marked invalid, and the text left.
fn refused(field: fn(Bind<'_, Option<f64>>) -> NumberField<'_>, end: Key) -> (usize, bool, String) {
    let seen = Rc::new(RefCell::new((0, false)));
    let heard = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = field(Bind::given(Some(10.0))).select_on_focus().id_salt("size").show(ui);
        let mut heard = heard.borrow_mut();
        heard.0 += usize::from(out.edit.rejected);
        heard.1 = out.invalid;
        NumberField::new("Other", Bind::given(Some(1.0))).id_salt("other").show(ui);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(typed("3**"));
    fixture.settle();
    fixture.key(end, Modifiers::NONE).settle();
    let (times, invalid) = *seen.borrow();
    (times, invalid, shown_text(&mut fixture))
}

#[trial]
fn r742_the_app_hears_of_refused_text() {
    assert_eq!(refused(width, Key::Enter), (1, false, "10".to_owned()));
    assert_eq!(refused(width, Key::Tab), (1, false, "10".to_owned()));
    assert_eq!(refused(width, Key::Escape).0, 0, "Escape is the user's own");
}

#[trial]
fn r921_refused_text_stays_marked_invalid() {
    assert_eq!(refused(duration, Key::Tab), (0, true, "3**".to_owned()));
}

/// Where the wheel lands from `start` in a field of `step`, by the app's code or by the option craft-libs#10286 added.
fn wheeled(own: bool, start: f64, step: f64, lines: f32, held: Modifiers) -> Option<f64> {
    let value = Rc::new(Cell::new(Some(start)));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let set = |over: &mut Overrides| {
            if own {
                over.change(&WHEEL_ON_STEPS);
            } else {
                over.values.set(NumberWheelSteps::Grid);
            }
        };
        with_env(ui, set, |ui| {
            NumberField::new("Size", Bind::bound(&mut now)).range(0.0..=40.3).step(step).id_salt("size").show(ui);
        });
        shown.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(vec![moved(at.rect.center())]);
    fixture.hold(held).frame(vec![turned(lines, held)]).settle();
    value.get()
}

/// The app's code lands on a multiple of the step, where the option lands too in all but three of these cases. The hook
/// sees the value after the field rounded it to Alt's tenth and held it to the range: from 30.25 Alt lands one tenth
/// further, and a Shift turn past the range's end stops at the last ten, where the option goes to the end. No rule can
/// match all of them: from 30.25 one Shift notch and three ask the same, 40.3 by a step of 10.
#[trial]
fn r980_the_wheel_lands_where_the_option_does() {
    let mut apart = Vec::new();
    for (start, step, lines) in [(30.25, 1.0, 1.0), (30.25, 1.0, -1.0), (30.25, 1.0, 3.0), (30.25, 0.5, 1.0), (30.0, 0.5, -2.0), (40.0, 1.0, 1.0)] {
        for (name, held) in [("", Modifiers::NONE), ("Alt", Modifiers::ALT), ("Shift", Modifiers::SHIFT)] {
            let [own, option] = [true, false].map(|own| wheeled(own, start, step, lines, held).expect("a number"));
            assert_ne!(own, start, "from {start} by {step}, {lines} notches, {name}");
            if own != option {
                apart.push((start, step, lines, name, own, option));
            }
        }
    }
    assert_eq!(apart, [(30.25, 1.0, 1.0, "Alt", 30.4, 30.3), (30.25, 1.0, 3.0, "Alt", 30.6, 30.5), (30.25, 1.0, 3.0, "Shift", 40.0, 40.3)]);
}
