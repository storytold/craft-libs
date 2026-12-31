//! `before_input` and `before_edit`: what an app writes, and what the control then does.

use craft_behavior::{EditEvent, Intent, Mixed, NavMove, PartKey};
use craft_host::target::Os;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, Change, EditCause, EditReply, Entry, HookProps as _, InputReply, MemoProps, MemoView, Props as _, Role, Show as _, Tracked, bind_tracked,
    input_for_app, select_text,
};
use craft_ui::form::{SliderField, SliderFieldLayout};
use craft_ui::menu::MenuItem;
use craft_ui::menu::bar::{MenuBar, MenuTitle};
use craft_ui::pickers::UnitSelect;
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
use craft_ui::runtime::env::{EnvValue, Overrides, UnitKind, with_env};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::focus::{AccessActionKind, set_value, take_submit};
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::text::{caret, widget_id};
use craft_ui::testing::{Fixture, audit_replays, trial};
use craft_ui::text::{LinkMode, LinkedFields, NamedOr, NumberField, NumberName, NumberPick, TextField};
use craft_ui::value_drag::{RangeSlider, Slider};
use egui::{Event, ImeEvent, Key, Modifiers, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

/// What a hook noted.
pub(super) struct Log<T>(Arc<Mutex<Vec<T>>>);

impl<T> Clone for Log<T> {
    fn clone(&self) -> Self {
        Log(self.0.clone())
    }
}

impl<T> Log<T> {
    pub(super) fn new() -> Self {
        Log(Arc::default())
    }

    pub(super) fn push(&self, item: T) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(item);
    }

    /// What was noted since the last call.
    pub(super) fn take(&self) -> Vec<T> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

pub(super) type Shared = Rc<Cell<Option<f64>>>;

/// A fixture with one field over a value, built by `field`, focused by a click and with its text selected.
pub(super) fn focused(start: f64, field: impl Fn(NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> + 'static) -> (Fixture, Shared) {
    let value = Rc::new(Cell::new(Some(start)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        field(NumberField::new("Size", Bind::bound(&mut now)).select_on_focus()).id_salt("size").show(ui);
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(vec![moved(at.rect.center())]);
    (fixture, value)
}

pub(super) fn typed(text: &str) -> Vec<Event> {
    vec![Event::Text(text.into())]
}

pub(super) fn press(key: Key) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }).to_vec()
}

/// A wheel turn of `lines` with `modifiers` held, as the window system sends it.
pub(super) fn turned(lines: f32, modifiers: Modifiers) -> Event {
    let mut event = wheel_lines(lines);
    if let Event::MouseWheel { modifiers: held, .. } = &mut event {
        *held = modifiers;
    }
    event
}

/// The text painted in the field.
pub(super) fn shown_text(fixture: &mut Fixture) -> String {
    let rect = fixture.by_label("Size").expect("the field").rect;
    fixture.texts().iter().filter(|run| rect.contains_rect(run.rect)).map(|run| run.text.clone()).collect()
}

fn to_fives(value: Option<f64>) -> Option<f64> {
    value.map(|value| (value / 5.0).round() * 5.0)
}

/// A hook that replaces a typed value leaves the draft alone: "42" typed in two keystrokes commits 40, not "52".
#[trial]
fn a_hook_that_changes_a_typed_value_keeps_the_draft() {
    let (mut fixture, value) = focused(10.0, |field| field.before_edit(|edit| EditReply::Use(to_fives(*edit.new))));
    fixture.frame(typed("4"));
    fixture.settle();
    assert_eq!(value.get(), Some(5.0));
    fixture.frame(typed("2"));
    fixture.settle();
    assert_eq!(value.get(), Some(40.0));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(40.0), "40"));
}

/// Shows control `at` over the first of `values`: a number field, a slider field in each layout, a number with a unit, and
/// linked fields with the link off and on.
fn with_number_field(ui: &mut egui::Ui, at: usize, values: &mut [Mixed<Option<f64>>; 2]) {
    let mut first = values[0].same().copied().flatten();
    match at {
        0 => _ = NumberField::new("Size", Bind::bound(&mut first)).show(ui),
        1 | 2 => {
            let mut now = first.unwrap_or_default();
            let layout = if at == 1 { SliderFieldLayout::Inline } else { SliderFieldLayout::Stacked };
            SliderField::new("Size", Bind::bound(&mut now), 0.0..=100.0).layout(layout).show(ui);
            first = Some(now);
        }
        3 => {
            let units = [Entry::new(UnitKind::Centimetres, "cm"), Entry::new(UnitKind::Inches, "in")];
            UnitSelect::new("Size", Bind::bound(&mut first), Bind::given(UnitKind::Centimetres), &units).show(ui);
        }
        _ => {
            LinkedFields::new("Size", Bind::bound(&mut *values), Bind::given(at == 5)).mode(LinkMode::Equal).range(0.0..=100.0).show(ui);
            return;
        }
    }
    values[0] = Mixed::Same(first);
}

static FIVES_HERE: Change<NumberField<'static, Option<f64>>> =
    NumberField::change("trial.fives-here", |field, _| field.before_edit(|edit| EditReply::Use(to_fives(*edit.new))));

/// A rule set on the number fields of an area leaves the text alone while it is typed, in every control that holds one: 4
/// and 2 show "42" over 40, and Enter shows 40.
#[trial]
fn a_rule_that_rounds_keeps_the_typed_text_in_each_control() {
    for at in 0..6 {
        let values = Rc::new(RefCell::new(Mixed::each([Some(10.0), Some(20.0)])));
        let held = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            with_env(ui, |over| _ = over.change(&FIVES_HERE), |ui| with_number_field(ui, at, &mut held.borrow_mut()));
        });
        fixture.settle();
        let field = fixture.by_role(Role::SPIN_BUTTON).into_iter().next().expect("the number field");
        fixture.click(&field).key(Key::A, Modifiers::COMMAND).settle();
        for (event, text, expected) in [(typed("4"), "4", 5.0), (typed("2"), "42", 40.0), (press(Key::Enter), "40", 40.0)] {
            fixture.frame(event).settle();
            let shown: String = fixture.texts().iter().filter(|run| field.rect.contains(run.rect.center())).map(|run| run.text.clone()).collect();
            let digits: String = shown.chars().filter(char::is_ascii_digit).collect();
            let value = values.borrow()[0].same().copied().flatten();
            assert_eq!((digits.as_str(), value), (text, Some(expected)), "control {at}");
        }
        if at == 5 {
            assert_eq!(values.borrow()[1], Mixed::Same(Some(40.0)), "the linked field takes the corrected number");
        }
    }
}

/// A wheel notch lands on a multiple of the step; typed values keep their decimals.
#[trial]
fn the_wheel_lands_on_multiples_and_typing_does_not() {
    let (mut fixture, value) = focused(30.25, |field| {
        field.before_edit(|edit| match (edit.cause, edit.old, edit.new) {
            (EditCause::Wheel, Some(Some(old)), Some(new)) => EditReply::Use(Some(if new > old { new.floor() } else { new.ceil() })),
            _ => EditReply::Accept,
        })
    });
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.settle();
    assert_eq!(value.get(), Some(31.0));
    fixture.frame(typed("7.5"));
    fixture.settle();
    assert_eq!(value.get(), Some(7.5));
}

/// A refused key step leaves the value; the same press without the refusal steps it.
#[trial]
fn a_refused_key_step_leaves_the_value() {
    for (refuse, expected) in [(false, 11.0), (true, 10.0)] {
        let (mut fixture, value) = focused(10.0, move |field| {
            field.before_edit(move |edit| if refuse && edit.cause == EditCause::Key { EditReply::Refuse } else { EditReply::Accept })
        });
        fixture.frame(press(Key::ArrowUp));
        fixture.settle();
        assert_eq!(value.get(), Some(expected), "refuse: {refuse}");
    }
}

/// A refused typed value never reaches the app, and the edit's end puts the text back.
#[trial]
fn a_refused_typed_value_is_put_back() {
    let (mut fixture, value) =
        focused(10.0, |field| field.before_edit(|edit| if edit.new.is_some_and(|new| new > 20.0) { EditReply::Refuse } else { EditReply::Accept }));
    fixture.frame(typed("4"));
    fixture.frame(typed("2"));
    fixture.settle();
    assert_eq!(shown_text(&mut fixture), "42", "the draft stays while it is typed");
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert!(value.get().is_some_and(|value| value <= 20.0), "{:?}", value.get());
    assert_ne!(shown_text(&mut fixture), "42");
}

/// A typed decimal separator never reaches the text.
#[trial]
fn a_typed_separator_is_dropped() {
    let (mut fixture, value) = focused(10.0, |field| {
        field.before_input(|input| match input.intent {
            Intent::Text(text) if matches!(&**text, "." | ",") => InputReply::App,
            _ => InputReply::Control,
        })
    });
    for key in ["3", ",", "6"] {
        fixture.frame(typed(key));
    }
    fixture.settle();
    assert_eq!(value.get(), Some(36.0));
}

/// The app takes the arrows: the field does not step, and the app hears of it once.
#[trial]
fn an_arrow_the_app_takes_is_reported() {
    let value = Rc::new(Cell::new(Some(10.0)));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let (held, heard) = (value.clone(), taken.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Size", Bind::bound(&mut now))
            .id_salt("size")
            .before_input(|input| if matches!(input.intent, Intent::Move(NavMove::Up, _)) { InputReply::App } else { InputReply::Control })
            .show(ui);
        heard.borrow_mut().extend(input_for_app(&out.edit.response));
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(press(Key::ArrowUp));
    fixture.settle();
    assert_eq!(value.get(), Some(10.0));
    assert_eq!(taken.borrow().len(), 1);
}

/// The app's preference that Enter in a number field stays in it, as a value of the scope.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, EnvValue, MemoProps)]
struct EnterStays(bool);

/// For every number field of the app: Enter commits the number and never reaches the dialog's OK.
static ENTER_STAYS: Change<NumberField<'static, Option<f64>>> = NumberField::change("trial.enter-stays", |field, cx| {
    if !cx.env.get::<EnterStays>().0 {
        return field;
    }
    field.before_input(|input| if matches!(input.intent, Intent::Submit) { InputReply::ControlOnly } else { InputReply::Control })
});

#[trial]
fn enter_stays_in_every_number_field_of_the_app() {
    for stays in [false, true] {
        let value = Rc::new(Cell::new(Some(10.0)));
        let submits = Rc::new(Cell::new(0));
        let (held, heard) = (value.clone(), submits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let set = |over: &mut Overrides| {
                over.values.set(EnterStays(stays));
                over.change(&ENTER_STAYS);
            };
            with_env(ui, set, |ui| {
                let mut now = held.get();
                NumberField::new("Size", Bind::bound(&mut now)).select_on_focus().id_salt("size").show(ui);
                held.set(now);
            });
            if take_submit(ui.ctx()) {
                heard.set(heard.get() + 1);
            }
        });
        fixture.settle();
        let at = fixture.by_label("Size").expect("the field");
        fixture.click(&at).settle();
        fixture.frame(typed("12"));
        fixture.frame(press(Key::Enter));
        fixture.settle();
        assert_eq!(value.get(), Some(12.0));
        assert_eq!(submits.get() > 0, !stays, "stays: {stays}, {} reached the dialog", submits.get());
    }
}

/// `Around`: the field never sees Enter, the dialog does.
#[trial]
fn enter_sent_around_the_field_reaches_the_dialog() {
    let submits = Rc::new(Cell::new(0));
    let commits = Rc::new(Cell::new(0));
    let (heard, committed) = (submits.clone(), commits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::given(Some(10.0)))
            .select_on_focus()
            .id_salt("size")
            .before_input(|input| if matches!(input.intent, Intent::Submit) { InputReply::Around } else { InputReply::Control })
            .show(ui);
        committed.set(committed.get() + out.edit.events.iter().filter(|event| matches!(event, craft_behavior::EditEvent::Commit { .. })).count());
        if take_submit(ui.ctx()) {
            heard.set(heard.get() + 1);
        }
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(typed("12"));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!((submits.get() > 0, commits.get()), (true, 0));
}

/// A click on the field's text opens its list.
#[trial]
fn a_click_opens_the_presets() {
    for opens in [false, true] {
        let presets = vec![Entry::new(NumberPick::Number(12.0), "12 px"), Entry::new(NumberPick::Number(24.0), "24 px")];
        let mut fixture = Fixture::new(move |ui| {
            NumberField::new("Size", Bind::given(Some(10.0)))
                .id_salt("size")
                .presets(&presets)
                .before_input(move |input| match input.intent {
                    Intent::Activate if opens => InputReply::Instead(Intent::Open),
                    _ => InputReply::Control,
                })
                .show(ui);
        });
        fixture.settle();
        let at = fixture.by_label("Size").expect("the field").rect.left_center() + egui::vec2(12.0, 0.0);
        fixture.click_at(at).settle();
        assert_eq!(fixture.by_label("12 px").is_some(), opens, "opens: {opens}");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(fixture.by_label("12 px").is_none(), "Escape closes it");
    }
}

/// The hooks on a second control: a slider whose arrows belong to the app and whose drag lands on tens.
#[trial]
fn a_slider_takes_the_same_hooks() {
    let value = Rc::new(Cell::new(50.0));
    let heard = Rc::new(Cell::new(0));
    let (held, taken) = (value.clone(), heard.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = Slider::new(Bind::bound(&mut now), 0.0..=100.0)
            .label("Level")
            .id_salt("level")
            .before_input(|input| if matches!(input.intent, Intent::Move(NavMove::Forward, _)) { InputReply::App } else { InputReply::Control })
            .before_edit(|edit| match edit.cause {
                EditCause::Pointer => EditReply::Use((edit.new / 10.0).round() * 10.0),
                _ => EditReply::Accept,
            })
            .show(ui);
        taken.set(taken.get() + input_for_app(&out.response).len());
        held.set(now);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!((value.get(), heard.get()), (50.0, 1), "the app has the arrow");
    fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(value.get(), 49.0, "the slider has the other arrow, and a key step is not rounded");
    let at = fixture.by_label("Level").expect("the slider").rect;
    fixture.click_at(at.lerp_inside(egui::vec2(0.23, 0.5))).settle();
    assert_eq!(value.get() % 10.0, 0.0, "a press lands on tens: {}", value.get());
    assert_ne!(value.get(), 50.0);
}

/// A screen reader's change passes the edit hook with its own cause.
#[trial]
fn a_screen_readers_value_passes_the_hook() {
    let (mut fixture, value) = focused(10.0, |field| {
        field.before_edit(|edit| if edit.cause == EditCause::Assistive { EditReply::Use(to_fives(*edit.new)) } else { EditReply::Accept })
    });
    let id = fixture.focused_stop().expect("the field has the focus").0;
    fixture.frame(vec![set_value(id, 23.0)]);
    fixture.settle();
    assert_eq!(value.get(), Some(25.0));
}

/// The nearest hook has the last word: the control's own runs after the area's.
#[trial]
fn the_controls_own_hook_runs_after_the_areas() {
    static DOUBLED: Change<NumberField<'static, Option<f64>>> =
        NumberField::change("trial.doubled", |field, _| field.before_edit(|edit| EditReply::Use(edit.new.map(|new| new * 2.0))));
    let value = Rc::new(Cell::new(Some(1.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        with_env(
            ui,
            |over| {
                over.change(&DOUBLED);
            },
            |ui| {
                let own = NumberField::new("Size", Bind::bound(&mut now)).select_on_focus().id_salt("size");
                own.before_edit(|edit| EditReply::Use(edit.new.map(|new| new + 1.0))).show(ui);
            },
        );
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.frame(typed("5"));
    fixture.frame(press(Key::Enter));
    fixture.settle();
    assert_eq!(value.get(), Some(11.0), "5 doubled by the area, then one more by the field");
}

/// A field in a memoized view: its hook runs when input arrives though nothing changed before, and it follows app state
/// the view reads.
#[derive(MemoProps)]
struct Row<'a> {
    value: Bind<'a, Option<f64>>,
    fives: &'a Tracked<bool>,
}

fn row(props: &mut Row<'_>, ui: &mut egui::Ui) {
    let fives = **props.fives;
    NumberField::new("Size", props.value.reborrowed())
        .select_on_focus()
        .id_salt("size")
        .before_edit(move |edit| if fives { EditReply::Use(to_fives(*edit.new)) } else { EditReply::Accept })
        .show(ui);
}

#[trial]
fn a_hook_in_a_settled_view_runs_and_follows_app_state() {
    let value = Rc::new(RefCell::new(Tracked::new(Some(10.0))));
    let fives = Rc::new(RefCell::new(Tracked::new(false)));
    let (held, rule) = (value.clone(), fives.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut held = held.borrow_mut();
        MemoView::new("row", Row { value: bind_tracked!(held), fives: &rule.borrow() }, row).show(ui);
    });
    for (on, expected) in [(false, 11.0), (true, 10.0)] {
        *value.borrow_mut() = Tracked::new(Some(10.0));
        fives.borrow_mut().edit(|fives| *fives = on);
        for _ in 0..30 {
            fixture.frame(Vec::new());
        }
        let at = fixture.by_label("Size").expect("the field");
        fixture.click(&at).settle();
        for _ in 0..30 {
            fixture.frame(Vec::new());
        }
        fixture.frame(press(Key::ArrowUp));
        fixture.settle();
        assert_eq!(**value.borrow(), Some(expected), "fives: {on}");
    }
}

/// Text an input method puts in is not typing: an input hook that refuses all typed text leaves it as it is without one.
#[trial]
fn an_input_methods_text_passes_a_hook_on_typed_text() {
    fn refuses(field: NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> {
        field.before_input(|input| if matches!(input.intent, Intent::Text(_)) { InputReply::App } else { InputReply::Control })
    }
    let composed = |hook: bool, typed_first: bool| {
        let (mut fixture, value) = focused(10.0, move |field| if hook { refuses(field) } else { field });
        if typed_first {
            fixture.frame(typed("5")).settle();
            assert_eq!(value.get(), Some(if hook { 10.0 } else { 5.0 }));
        }
        fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "7".to_owned(), active_range_chars: None })]).settle();
        fixture.frame(vec![Event::Ime(ImeEvent::Commit("7".to_owned()))]).settle();
        fixture.frame(press(Key::Enter)).settle();
        value.get()
    };
    assert_eq!(composed(true, false), composed(false, false));
    assert_eq!(composed(true, true), composed(false, false));
}

/// A refused character leaves the selection: the next one replaces the number.
#[trial]
fn a_refused_character_keeps_the_selection() {
    let (mut fixture, value) = focused(10.0, |field| {
        field.before_input(|input| match input.intent {
            Intent::Text(text) if &**text == "." => InputReply::App,
            _ => InputReply::Control,
        })
    });
    fixture.frame(typed(".")).settle();
    fixture.frame(typed("7")).settle();
    assert_eq!(value.get(), Some(7.0));
}

type Heard = Rc<RefCell<Vec<EditEvent<Option<f64>>>>>;

/// An unfocused field over 10 whose body scrubs, and the edit events it reports.
fn scrubbed(field: impl Fn(NumberField<'_, Option<f64>>) -> NumberField<'_, Option<f64>> + 'static) -> (Fixture, Shared, Heard) {
    let (value, heard) = (Rc::new(Cell::new(Some(10.0))), Heard::default());
    let (held, events) = (value.clone(), heard.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = field(NumberField::new("Size", Bind::bound(&mut now))).id_salt("size").show(ui);
        events.borrow_mut().extend(out.edit.events.iter().cloned());
        held.set(now);
    });
    fixture.settle();
    (fixture, value, heard)
}

/// A drag whose every value a hook changes stays one undo step.
#[trial]
fn a_drag_with_changed_values_is_one_edit() {
    let (mut fixture, value, heard) = scrubbed(|field| field.before_edit(|edit| EditReply::Use(to_fives(*edit.new))));
    let at = fixture.by_label("Size").expect("the field").center();
    fixture.drag_at(at, vec2(23.0, 0.0)).settle();
    let (mut ids, mut commits) = (Vec::new(), Vec::new());
    for event in heard.borrow().iter() {
        match event {
            EditEvent::Begin { id, .. } => ids.push(*id),
            EditEvent::Update { id, value, .. } => {
                assert_eq!(*value, to_fives(*value));
                ids.push(*id);
            }
            EditEvent::Commit { id, after, .. } => {
                commits.push(*after);
                ids.push(*id);
            }
            other => panic!("{other:?}"),
        }
    }
    ids.dedup();
    assert_eq!((ids.len(), commits), (1, vec![value.get()]));
    assert_ne!(value.get(), Some(10.0));
}

/// A drag refused past 20 stops there, and goes on when it comes back.
#[trial]
fn a_drag_refused_halfway_goes_on_when_it_comes_back() {
    let (mut fixture, value, heard) =
        scrubbed(|field| field.before_edit(|edit| if edit.new.is_some_and(|new| new > 20.0) { EditReply::Refuse } else { EditReply::Accept }));
    let at = fixture.by_label("Size").expect("the field").center();
    fixture.drag_hold_at(at, vec2(40.0, 0.0));
    let stopped = value.get();
    assert!(stopped.is_some_and(|value| (10.0..=20.0).contains(&value)), "{stopped:?}");
    fixture.frame(vec![moved(at + vec2(4.0, 0.0))]);
    fixture.release_at(at + vec2(4.0, 0.0)).settle();
    assert_eq!(value.get(), Some(14.0), "stopped at {stopped:?}; {:?}", heard.borrow());
}

/// An area's hook reaches the slider a number field opens in a popup.
static POPUP_SLIDER: Change<Slider<'static>> = Slider::change("trial.popup-slider", |slider, _| slider.before_edit(|_| EditReply::Use(77.0)));

#[trial]
fn an_areas_hook_reaches_a_slider_in_a_popup() {
    let value = Rc::new(Cell::new(Some(10.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let set = |over: &mut Overrides| {
            over.change(&POPUP_SLIDER);
        };
        with_env(ui, set, |ui| {
            NumberField::new("Size", Bind::bound(&mut now)).range(0.0..=100.0).popup_slider(0.0..=100.0).id_salt("size").show(ui);
        });
        held.set(now);
    });
    fixture.settle();
    let at = fixture.by_label("Size").expect("the field");
    fixture.click(&at).settle();
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(77.0));
}

/// Shows a check box and then a range slider, runs `act`, and gives what the hook was told made each edit.
fn causes(act: impl Fn(&mut Fixture)) -> Vec<EditCause> {
    let seen = Log::new();
    let heard = seen.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (box_heard, range_heard) = (heard.clone(), heard.clone());
        Checkbox::new(Bind::given(false))
            .label("Box")
            .before_edit(move |edit| {
                box_heard.push(edit.cause);
                EditReply::Accept
            })
            .show(ui);
        RangeSlider::new(Bind::given((Mixed::Same(20.0), Mixed::Same(80.0))), 0.0..=100.0)
            .label("Range")
            .before_edit(move |edit| {
                range_heard.push(edit.cause);
                EditReply::Accept
            })
            .show(ui);
    });
    fixture.settle();
    act(&mut fixture);
    fixture.settle();
    seen.take()
}

/// The hook of any control is told whether a click, a key, a screen reader or the wheel made the edit.
#[trial]
fn each_control_says_what_made_an_edit() {
    let click = causes(|fixture| {
        let at = fixture.by_label("Box").expect("the box");
        fixture.click(&at);
    });
    assert_eq!(click, [EditCause::Pointer]);
    let key = causes(|fixture| {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.key(Key::Space, Modifiers::NONE);
    });
    assert_eq!(key, [EditCause::Key]);
    let assistive = causes(|fixture| {
        let at = fixture.by_label("Box").expect("the box");
        fixture.access(AccessActionKind::Click, &at);
    });
    assert_eq!(assistive, [EditCause::Assistive]);
    let wheel = causes(|fixture| {
        fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle();
        let at = fixture.by_label("Range").expect("the slider");
        fixture.frame(vec![moved(at.rect.center())]).settle();
        fixture.frame(vec![wheel_lines(1.0)]);
    });
    assert_eq!(wheel, [EditCause::Wheel]);
}

/// The step a hook is told is the one the press took: Alt's tenth and Shift's ten, and whole numbers in a whole-only
/// field with a popup slider. A key and a wheel notch say the same.
#[trial]
fn an_edit_says_its_step() {
    for (whole, held, expected) in [
        (false, Modifiers::NONE, 0.5),
        (false, Modifiers::ALT, 0.05),
        (false, Modifiers::SHIFT, 5.0),
        (true, Modifiers::NONE, 1.0),
        (true, Modifiers::SHIFT, 10.0),
    ] {
        let seen = Log::new();
        let heard = seen.clone();
        let (mut fixture, _) = focused(10.0, move |field| {
            let heard = heard.clone();
            let field = field.range(0.0..=100.0).step(0.5);
            let field = if whole { field.whole_only(true).popup_slider(0.0..=100.0) } else { field };
            field.before_edit(move |edit| {
                heard.push(edit.step.map(|step| (step * 1e6).round() / 1e6));
                EditReply::Accept
            })
        });
        fixture.key(Key::ArrowUp, held).settle();
        assert_eq!(seen.take(), [Some(expected)], "a key, whole: {whole}, {held:?}");
        fixture.hold(held).frame(vec![turned(1.0, held)]).settle();
        let steps = seen.take();
        assert!(steps.contains(&Some(expected)), "the wheel, whole: {whole}, {held:?}: {steps:?}");
    }
}

/// The one name a kerning field takes beside its numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics;

impl NumberName for Metrics {
    fn id(self) -> u32 {
        METRICS_ROW
    }

    fn from_id(id: u32) -> Option<Self> {
        (id == METRICS_ROW).then_some(Metrics)
    }
}

const METRICS_ROW: u32 = 7;

/// The same hooks for a field that takes a name or a number, set for an area: a typed number is rounded with its text
/// kept, and a name passes.
static KERNING_FIVES: Change<NumberField<'static, NamedOr<Metrics>>> = NumberField::change("trial.kerning-fives", |field, _| {
    field
        .before_input(|input| if matches!(input.intent, Intent::Text(text) if &**text == ".") { InputReply::App } else { InputReply::Control })
        .before_edit(|edit| match edit.new {
            NamedOr::Number(number) => EditReply::Use(NamedOr::Number((number / 5.0).round() * 5.0)),
            _ => EditReply::Accept,
        })
});

#[trial]
fn a_field_of_names_and_numbers_takes_the_hooks() {
    let value = Rc::new(Cell::new(NamedOr::Number(10.0)));
    let held = value.clone();
    let presets = [Entry::new(NumberPick::Choice(METRICS_ROW), "Metrics"), Entry::new(NumberPick::Number(23.0), "23")];
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let set = |over: &mut Overrides| {
            over.change(&KERNING_FIVES);
        };
        with_env(ui, set, |ui| NumberField::named("Size", Bind::bound(&mut now)).presets(&presets).select_on_focus().id_salt("size").show(ui));
        held.set(now);
    });
    fixture.settle();
    let field = fixture.by_label("Size").expect("the field");
    fixture.click(&field).settle();
    for text in ["4", ".", "2"] {
        fixture.frame(typed(text)).settle();
    }
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (NamedOr::Number(40.0), "42"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(shown_text(&mut fixture), "40");
    fixture.key(Key::A, Modifiers::COMMAND).type_text("metrics").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), NamedOr::Named(Metrics));
    fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
    let row = fixture.by_label("23").expect("the list is open");
    fixture.click(&row).settle();
    assert_eq!(value.get(), NamedOr::Number(25.0), "a preset passes the hook too");
}

/// A screen reader's click and its toggle by Enter or Space reach `before_input` as the same intent: a hook that takes
/// one takes the other, and can't tell them apart.
#[trial]
fn a_screen_readers_click_is_asked_about_as_a_key_is() {
    for takes in [false, true] {
        let (on, asked) = (Rc::new(Cell::new(false)), Rc::new(RefCell::new(Vec::new())));
        let (held, heard) = (on.clone(), asked.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let heard = heard.clone();
            let out = Checkbox::new(Bind::bound(&mut now))
                .label("On")
                .before_input(move |input| if takes && *input.intent == Intent::Activate { InputReply::App } else { InputReply::Control });
            let out = out.show(ui);
            heard.borrow_mut().extend(input_for_app(&out.response));
            held.set(now);
        });
        fixture.settle();
        let node = fixture.by_label("On").expect("the box");
        fixture.access(AccessActionKind::Click, &node).settle();
        assert_eq!((on.get(), asked.borrow().len()), (!takes, usize::from(takes)), "a screen reader's click");
        fixture.access(AccessActionKind::Focus, &node).settle();
        fixture.key(Key::Space, Modifiers::NONE).settle();
        assert_eq!((on.get(), asked.borrow().len()), (false, 2 * usize::from(takes)), "Space");
        assert!(asked.borrow().iter().all(|intent| *intent == Intent::Activate), "{:?}", asked.borrow());
    }
}

/// A value a screen reader sets while text is typed passes the rule, and goes on being editable.
#[trial]
fn a_screen_readers_value_over_typed_text_passes_the_rule() {
    let (mut fixture, value) = focused(10.0, |field| field.before_edit(|edit| EditReply::Use(to_fives(*edit.new))));
    fixture.frame(typed("4")).settle();
    let id = fixture.focused_stop().expect("the field has the focus").0;
    fixture.frame(vec![set_value(id, 23.0)]).settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(25.0), "25"));
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(25.0));
}

/// Composed text that ends as a number passes the rule as typed text does, and stays as composed until Enter.
#[trial]
fn a_composed_number_passes_the_rule_and_keeps_its_text() {
    let (mut fixture, value) = focused(10.0, |field| field.before_edit(|edit| EditReply::Use(to_fives(*edit.new))));
    fixture.frame(typed("4")).settle();
    fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "2".to_owned(), active_range_chars: None })]).settle();
    fixture.frame(vec![Event::Ime(ImeEvent::Commit("2".to_owned()))]).settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(40.0), "42"));
    fixture.frame(press(Key::Enter)).settle();
    assert_eq!((value.get(), shown_text(&mut fixture).as_str()), (Some(40.0), "40"));
}

/// A menu's access key and an app command's shortcut work beside a slider whose hook takes all its input, and the hook
/// is not asked about either. A key the slider would take goes to the hook, and is no shortcut in that pass.
#[trial]
fn access_keys_and_commands_come_before_a_hook() {
    const RUN: &str = "hooksTrial.run";
    for (chord, key, runs) in [("F7", Key::F7, true), ("Up", Key::ArrowUp, false)] {
        let taken = Rc::new(RefCell::new(Vec::new()));
        let heard = taken.clone();
        let mut fixture = Fixture::new(move |ui| {
            MenuBar::new("Main menu", vec![MenuTitle::new("&File", |ui| _ = MenuItem::new("New").show(ui))]).show(ui);
            let out = Slider::new(Bind::given(10.0), 0.0..=100.0).label("Size").before_input(|_| InputReply::App).show(ui);
            heard.borrow_mut().extend(input_for_app(&out.response).into_iter().filter(|intent| !matches!(intent, Intent::Release { .. })));
        });
        fixture.os(Os::Linux);
        let binding = Binding::parse(chord).expect("the trial's chord parses");
        let catalog = AppCatalog::new(vec![CommandDef::new(RUN, "Run", Scope::app()).with_default(binding)], 1).expect("the trial's catalog");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        let slider = fixture.by_label("Size").expect("the slider");
        fixture.access(AccessActionKind::Focus, &slider).settle();
        taken.borrow_mut().clear();
        take_output(fixture.ctx());
        fixture.key(key, Modifiers::NONE).settle();
        let fired = take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id == RUN);
        assert_eq!((fired, taken.borrow().is_empty()), (runs, runs), "{chord}: {:?}", taken.borrow());
        taken.borrow_mut().clear();
        fixture.key(Key::F, Modifiers::ALT).settle();
        assert!(fixture.by_label("New").is_some(), "Alt+F opens the menu");
        assert!(taken.borrow().is_empty(), "{:?}", taken.borrow());
    }
}

/// A field in a memoized view whose app steps the number itself.
#[derive(MemoProps)]
struct Stepped<'a> {
    value: &'a mut Tracked<Option<f64>>,
}

fn stepped(props: &mut Stepped<'_>, ui: &mut egui::Ui) {
    let out = NumberField::new("Size", bind_tracked!(props.value))
        .id_salt("size")
        .before_input(|input| if matches!(input.intent, Intent::Move(NavMove::Up, _)) { InputReply::App } else { InputReply::Control })
        .show(ui);
    if !input_for_app(&out.edit.response).is_empty() {
        props.value.edit(|value| *value = value.map(|value| value + 1.0));
        select_text(&out.edit.response);
    }
}

/// The text an app has selected after it set the number is replaced by the next digit: in a settled view, for a number
/// that grows by a digit, and with an unread draft before it.
#[trial]
fn an_app_selects_the_text_after_it_set_the_number() {
    for (start, typed_first, expected) in [(9.0, None, 10.0), (100.0, Some("9"), 10.0), (9.0, Some("99"), 100.0)] {
        let value = Rc::new(RefCell::new(Tracked::new(Some(start))));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            MemoView::new("stepped", Stepped { value: &mut held.borrow_mut() }, stepped).show(ui);
        });
        fixture.settle();
        let field = fixture.by_label("Size").expect("the field");
        fixture.click(&field).settle();
        if let Some(text) = typed_first {
            fixture.key(Key::A, Modifiers::COMMAND).frame(typed(text));
        }
        fixture.idle(30);
        fixture.frame(press(Key::ArrowUp));
        fixture.idle(30);
        assert_eq!((**value.borrow(), shown_text(&mut fixture)), (Some(expected), expected.to_string()));
        fixture.frame(typed("5")).settle();
        assert_eq!((**value.borrow(), shown_text(&mut fixture).as_str()), (Some(5.0), "5"), "from {start}, typed {typed_first:?}");
    }
}

/// `select_text` works for a text field as for a number field.
#[trial]
fn an_app_selects_a_text_fields_text() {
    let text = Rc::new(RefCell::new("abc".to_owned()));
    let held = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        let out = TextField::new("Name", Bind::bound(&mut *held.borrow_mut()))
            .before_input(|input| if matches!(input.intent, Intent::Move(NavMove::Up, _)) { InputReply::App } else { InputReply::Control })
            .show(ui);
        if !input_for_app(&out.response).is_empty() {
            select_text(&out.response);
        }
    });
    fixture.settle();
    let field = fixture.by_label("Name").expect("the field");
    fixture.click(&field).key(Key::End, Modifiers::NONE).settle();
    fixture.frame(typed("d")).settle();
    assert_eq!(*text.borrow(), "abcd");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    fixture.frame(typed("x")).settle();
    assert_eq!(*text.borrow(), "x");
}

/// A name field an app selects the text of from outside the view it is in.
#[derive(MemoProps)]
struct Named<'a> {
    text: &'a mut Tracked<String>,
    enabled: bool,
}

thread_local! {
    /// The response of the name field, as the app keeps it from the field's last run.
    static NAME: RefCell<Option<egui::Response>> = const { RefCell::new(None) };
}

fn named(props: &mut Named<'_>, ui: &mut egui::Ui) {
    let out = TextField::new("Name", bind_tracked!(props.text)).id_salt("name").enabled(props.enabled).show(ui);
    NAME.set(Some(out.response));
}

/// What the name field is in a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Shown {
    Enabled,
    Disabled,
    Hidden,
}

/// The text the app and the name field share.
type NameText = Rc<RefCell<Tracked<String>>>;

/// The name field over "abc", in edit and settled with the caret at the start, in a memoized view or in none.
fn name_field(memoized: bool) -> (Fixture, NameText, Rc<Cell<Shown>>, egui::Response) {
    let (text, shown) = (Rc::new(RefCell::new(Tracked::new("abc".to_owned()))), Rc::new(Cell::new(Shown::Enabled)));
    let (held, now) = (text.clone(), shown.clone());
    let mut fixture = Fixture::new(move |ui| {
        if now.get() == Shown::Hidden {
            return;
        }
        let mut props = Named { text: &mut held.borrow_mut(), enabled: now.get() == Shown::Enabled };
        if memoized {
            MemoView::new("named", props, named).show(ui);
        } else {
            named(&mut props, ui);
        }
    });
    audit_replays(fixture.ctx(), true);
    fixture.settle();
    let field = fixture.by_label("Name").expect("the field");
    fixture.click(&field).key(Key::Home, Modifiers::NONE).settle();
    let response = NAME.take().expect("the field ran");
    (fixture, text, shown, response)
}

/// `select_text` from outside the field's view selects the text in the next frame, once: the view around the field runs
/// for it, though nothing else changed there.
#[trial]
fn an_app_selects_a_text_from_outside_the_fields_view() {
    for memoized in [false, true] {
        let (mut fixture, text, _, response) = name_field(memoized);
        let widget = widget_id(response.id, PartKey::new("text"));
        assert_eq!(caret(fixture.ctx(), widget), Some(0));
        select_text(&response);
        fixture.idle(1);
        assert_eq!(caret(fixture.ctx(), widget), Some(3), "memoized: {memoized}");
        fixture.key(Key::Home, Modifiers::NONE).settle();
        assert_eq!(caret(fixture.ctx(), widget), Some(0), "once, memoized: {memoized}");
        select_text(&response);
        fixture.idle(1).frame(typed("x")).settle();
        assert_eq!(text.borrow().as_str(), "x", "memoized: {memoized}");
    }
}

/// A field that is hidden or disabled in the pass after `select_text` drops the request: shown again, its caret is where
/// it was.
#[trial]
fn a_text_not_shown_for_its_selection_is_not_selected_later() {
    for memoized in [false, true] {
        for away in [Shown::Hidden, Shown::Disabled] {
            let (mut fixture, _, shown, response) = name_field(memoized);
            select_text(&response);
            shown.set(away);
            fixture.idle(1);
            shown.set(Shown::Enabled);
            fixture.idle(2);
            let caret = caret(fixture.ctx(), widget_id(response.id, PartKey::new("text")));
            assert_eq!(caret, Some(0), "{away:?}, memoized: {memoized}");
        }
    }
}

/// The caret a key moves in the hidden half of its blink shows again in a memoized view, whose replay would keep it
/// hidden: the audit compares each settled frame with a run.
#[trial]
fn a_caret_moved_while_hidden_shows_in_a_memoized_view() {
    let (mut fixture, ..) = name_field(true);
    // Each move starts the blink again, so the waits reach through a whole turn of it.
    for (at, frames) in (10..100).step_by(10).enumerate() {
        fixture.idle(frames).frame(press(if at % 2 == 0 { Key::ArrowRight } else { Key::ArrowLeft })).idle(3);
    }
}
