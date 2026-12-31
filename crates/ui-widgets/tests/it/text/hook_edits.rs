//! A `before_edit` rule under a running drag, in each control that drags a value, and the answers that refuse an edit.

use super::hooks::{Log, focused, press, turned, typed};
use craft_behavior::{EditEvent, Mixed};
use craft_ui::contract::{
    Bind, Change, EditAsk, EditCause, EditReply, EditResponse, Entry, HookProps, Props as _, Role, Show as _, ShowContainer as _, SideLabel, Validity,
};
use craft_ui::form::{Field, SliderField, SliderFieldLayout};
use craft_ui::pickers::UnitSelect;
use craft_ui::runtime::env::{Message, UnitKind, with_env};
use craft_ui::testing::focus::set_value;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, PopupSliderEscape, TextField};
use craft_ui::value_drag::{AngleDial, DialDrag, PointPicker, RangeSlider, Slider, ThumbRow};
use egui::accesskit::{Action, ActionData, ActionRequest, TreeId};
use egui::{Key, Modifiers, Pos2, Rect, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A control that drags a value, with the rule set where it corrects drags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Slider,
    RangeSlider,
    Dial,
    PointPicker,
    ThumbRow,
    Field,
    PopupSlider,
    /// The rule comes from the area.
    PopupSliderOfArea,
    /// The slider's Escape puts back the value from before it opened, and its edits are one gesture until it closes.
    RestoringPopupSlider,
    SliderField,
    StackedSliderField,
}

const CONTROLS: [Control; 11] = [
    Control::Slider,
    Control::RangeSlider,
    Control::Dial,
    Control::PointPicker,
    Control::ThumbRow,
    Control::Field,
    Control::PopupSlider,
    Control::PopupSliderOfArea,
    Control::RestoringPopupSlider,
    Control::SliderField,
    Control::StackedSliderField,
];

impl Control {
    fn has_popup(self) -> bool {
        matches!(self, Control::PopupSlider | Control::PopupSliderOfArea | Control::RestoringPopupSlider)
    }
}

/// What the rule makes of a proposed number; `None` refuses it.
type Rule = fn(f64) -> Option<f64>;

fn to_fives(value: f64) -> Option<f64> {
    Some((value / 5.0).round() * 5.0)
}

fn refuses(_: f64) -> Option<f64> {
    None
}

fn reply<V>(value: Option<V>) -> EditReply<V> {
    value.map_or(EditReply::Refuse, EditReply::Use)
}

type Pair = [Mixed<f64>; 2];

fn ruled(pair: Pair, rule: Rule) -> Option<Pair> {
    let [first, second] = pair.map(|value| match value {
        Mixed::Same(value) => rule(value).map(Mixed::Same),
        Mixed::Mixed => Some(Mixed::Mixed),
    });
    Some([first?, second?])
}

static SLIDER_FIVES: Change<Slider<'static>> =
    Slider::change("trial.slider-fives", |slider, _| slider.before_edit(|edit| reply(to_fives(*edit.new))));
static FIELD_FIVES: Change<NumberField<'static, Option<f64>>> =
    NumberField::change("trial.field-fives", |field, _| field.before_edit(|edit| reply(edit.new.map(to_fives))));

type Kinds = Rc<RefCell<Heard>>;

/// What a control reported: the kinds of its events, and the number it shows.
#[derive(Default)]
struct Heard {
    kinds: Vec<&'static str>,
    shown: Option<f64>,
}

fn note<V>(kinds: &Kinds, edit: &EditResponse<V>, number: impl Fn(&V) -> Mixed<f64>) {
    let mut heard = kinds.borrow_mut();
    heard.shown = edit.shown.as_ref().and_then(|shown| shown.same()).and_then(|shown| number(shown).same().copied());
    heard.kinds.extend(edit.events.iter().map(|event| match event {
        EditEvent::Begin { .. } => "Begin",
        EditEvent::Update { .. } => "Update",
        EditEvent::Commit { .. } => "Commit",
        EditEvent::Cancel { .. } => "Cancel",
        EditEvent::Set { .. } => "Set",
        _ => "other",
    }));
}

fn field(ui: &mut Ui, control: Control, values: &mut Pair, rule: Rule, kinds: &Kinds) {
    let mut now = match values[0] {
        Mixed::Same(value) => Mixed::Same(Some(value)),
        Mixed::Mixed => Mixed::Mixed,
    };
    let field = NumberField::new("Size", Bind::bound_mixed(&mut now)).range(0.0..=100.0).id_salt("size");
    let field = if control.has_popup() { field.popup_slider(0.0..=100.0) } else { field };
    let field = if control == Control::RestoringPopupSlider { field.popup_slider_escape(PopupSliderEscape::Restore) } else { field };
    let field = if control == Control::PopupSliderOfArea {
        field
    } else {
        field.before_edit(move |edit| reply(edit.new.map_or(Some(None), |new| rule(new).map(Some))))
    };
    let out = field.show(ui);
    note(kinds, &out.edit, |value| value.map_or(Mixed::Mixed, Mixed::Same));
    if let Mixed::Same(Some(value)) = now {
        values[0] = Mixed::Same(value);
    }
}

fn show(ui: &mut Ui, control: Control, values: &mut Pair, rule: Rule, kinds: &Kinds) {
    match control {
        Control::Slider => {
            let out =
                Slider::new(Bind::bound_mixed(&mut values[0]), 0.0..=100.0).label("Size").before_edit(move |edit| reply(rule(*edit.new))).show(ui);
            note(kinds, &out, |value| Mixed::Same(*value));
        }
        Control::RangeSlider => {
            let mut ends = (values[0], values[1]);
            let out = RangeSlider::new(Bind::bound(&mut ends), 0.0..=100.0)
                .label("Size")
                .before_edit(move |edit| reply(ruled([edit.new.0, edit.new.1], rule).map(|[low, high]| (low, high))))
                .show(ui);
            note(kinds, &out, |ends| ends.0);
            *values = [ends.0, ends.1];
        }
        Control::Dial => {
            let out = AngleDial::new(Bind::bound_mixed(&mut values[0]))
                .drag(DialDrag::Relative)
                .range(0.0..=100.0)
                .label("Size")
                .before_edit(move |edit| reply(rule(*edit.new)))
                .show(ui);
            note(kinds, &out, |value| Mixed::Same(*value));
        }
        Control::PointPicker => {
            let out = PointPicker::new(Bind::bound(values), 0.0..=100.0, 0.0..=100.0)
                .label("Size")
                .before_edit(move |edit| reply(ruled(*edit.new, rule)))
                .show(ui);
            note(kinds, &out, |point| point[0]);
        }
        Control::ThumbRow => {
            let out = ThumbRow::new(Bind::bound(values), 0.0..=100.0).label("Size").before_edit(move |edit| reply(ruled(*edit.new, rule))).show(ui);
            note(kinds, &out.edit, |row| row[0]);
        }
        Control::Field | Control::PopupSlider | Control::RestoringPopupSlider => field(ui, control, values, rule, kinds),
        Control::PopupSliderOfArea => with_env(ui, |over| _ = over.change(&FIELD_FIVES), |ui| field(ui, control, values, rule, kinds)),
        Control::SliderField | Control::StackedSliderField => {
            let layout = if control == Control::SliderField { SliderFieldLayout::Inline } else { SliderFieldLayout::Stacked };
            with_env(
                ui,
                |over| {
                    over.change(&SLIDER_FIVES);
                    over.change(&FIELD_FIVES);
                },
                |ui| {
                    let out = SliderField::new("Size", Bind::bound_mixed(&mut values[0]), 0.0..=100.0).layout(layout).show(ui);
                    note(kinds, &out.edit, |value| Mixed::Same(*value));
                },
            );
        }
    }
}

struct Trial {
    fixture: Fixture,
    values: Rc<RefCell<Pair>>,
    kinds: Kinds,
    control: Control,
    from: Pos2,
    /// The way along which the value grows.
    along: Vec2,
}

impl Trial {
    fn new(control: Control, start: Mixed<f64>, rule: Rule) -> Trial {
        let values = Rc::new(RefCell::new([start, Mixed::Same(90.0)]));
        let kinds = Kinds::default();
        let (held, heard) = (values.clone(), kinds.clone());
        let mut fixture = Fixture::new(move |ui| {
            show(ui, control, &mut held.borrow_mut(), rule, &heard);
        });
        fixture.settle();
        if control.has_popup() {
            let at = fixture.by_label("Size").expect("the field");
            fixture.click(&at).settle();
            fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
        }
        let role = if control == Control::Field { Role::SPIN_BUTTON } else { Role::SLIDER };
        let rect = match control {
            Control::PointPicker => fixture.by_label("Size").expect("the control").rect,
            _ => fixture.by_role(role).first().expect("the control").rect,
        };
        let (from, along) = Self::grip(control, rect);
        Trial { fixture, values, kinds, control, from, along }
    }

    /// Where a press takes the value 10, and the way to 100.
    fn grip(control: Control, rect: Rect) -> (Pos2, Vec2) {
        match control {
            Control::Field => (rect.center(), vec2(90.0, 0.0)),
            Control::Dial => (rect.center(), vec2(60.0, -60.0)),
            Control::RangeSlider => (rect.center(), vec2(80.0, 0.0)),
            Control::ThumbRow => (rect.center(), vec2(300.0, 0.0)),
            Control::PointPicker => (rect.lerp_inside(vec2(0.1, 0.9)), vec2(rect.width() * 0.8, 0.0)),
            _ => (rect.lerp_inside(vec2(0.1, 0.5)), vec2(rect.width() * 0.8, 0.0)),
        }
    }

    fn value(&self) -> Mixed<f64> {
        self.values.borrow()[0]
    }

    fn count(&self, kind: &str) -> usize {
        self.kinds.borrow().kinds.iter().filter(|other| **other == kind).count()
    }

    fn press(&mut self) {
        self.fixture.frame(vec![moved(self.from)]).frame(vec![button(self.from, true)]);
    }

    /// Moves to `share` of the way and rests there, and gives the value, which the control shows.
    fn move_to(&mut self, share: f32) -> Mixed<f64> {
        let at = self.from + self.along * share;
        self.fixture.frame(vec![moved(at)]).idle(2);
        let value = self.value();
        assert_eq!(self.kinds.borrow().shown, value.same().copied(), "{:?} shows its value", self.control);
        if self.control.has_popup()
            && let Some(slider) = self.fixture.by_role(Role::SLIDER).first()
        {
            let shown = self.fixture.tree().value_of(slider.node).and_then(|text| text.parse().ok());
            assert_eq!(shown, value.same().copied(), "the slider of {:?} shows the same", self.control);
        }
        value
    }

    /// Releases at `share` of the way and ends the edit.
    fn release(&mut self, share: f32) {
        self.fixture.frame(vec![button(self.from + self.along * share, false)]).settle();
        if self.control == Control::RestoringPopupSlider {
            self.fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
    }
}

fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// A drag whose values a rule corrects runs on through them and back to where it began, and is one edit.
#[trial]
fn a_corrected_drag_runs_on_and_is_one_edit() {
    for control in CONTROLS {
        for end in [0.0, 0.6] {
            let mut trial = Trial::new(control, Mixed::Same(10.0), to_fives);
            trial.press();
            let mut seen: Vec<f64> = Vec::new();
            for share in [0.13, 0.27, 0.41, 0.58, 0.83, 0.6] {
                seen.extend(trial.move_to(share).same().copied());
            }
            assert!(seen.iter().all(|value| value % 5.0 == 0.0), "{control:?}: {seen:?}");
            let mut distinct = seen.clone();
            distinct.sort_by(f64::total_cmp);
            distinct.dedup();
            assert!(distinct.len() >= 4, "{control:?} stops at a corrected value: {seen:?}, {:?}", trial.kinds.borrow().kinds);
            let last = trial.move_to(end);
            if end == 0.0 {
                assert_eq!(last, Mixed::Same(10.0), "{control:?} comes back: {seen:?}");
            }
            trial.release(end);
            assert_eq!(trial.value(), last, "{control:?} keeps the value of the last move");
            let counts = ["Begin", "Commit", "Cancel", "Set"].map(|kind| trial.count(kind));
            assert_eq!(counts, [1, 1, 0, 0], "{control:?}: {:?}", trial.kinds.borrow().kinds);
        }
    }
}

/// Escape under a corrected drag puts the start value back, and the rest of the drag changes nothing.
#[trial]
fn escape_ends_a_corrected_drag_at_the_start_value() {
    for control in CONTROLS {
        let mut trial = Trial::new(control, Mixed::Same(10.0), to_fives);
        trial.press();
        for share in [0.13, 0.41, 0.6] {
            trial.move_to(share);
        }
        assert_ne!(trial.value(), Mixed::Same(10.0), "{control:?}");
        trial.fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(trial.value(), Mixed::Same(10.0), "{control:?}: {:?}", trial.kinds.borrow().kinds);
        trial.move_to(0.3);
        trial.fixture.frame(vec![button(trial.from + trial.along * 0.3, false)]).settle();
        assert_eq!((trial.value(), trial.count("Commit")), (Mixed::Same(10.0), 0), "{control:?}: {:?}", trial.kinds.borrow().kinds);
    }
}

/// An edit refused over a mixed value leaves it mixed and reaches the app as no change, whatever makes it.
#[trial]
fn a_refused_edit_leaves_a_mixed_value() {
    for control in CONTROLS {
        if matches!(control, Control::PopupSliderOfArea | Control::SliderField | Control::StackedSliderField) {
            continue;
        }
        let mut trial = Trial::new(control, Mixed::Mixed, refuses);
        trial.press();
        for share in [0.2, 0.5, 0.7] {
            assert_eq!(trial.move_to(share), Mixed::Mixed, "{control:?}: {:?}", trial.kinds.borrow().kinds);
        }
        trial.release(0.7);
        for events in [press(Key::ArrowUp), press(Key::ArrowRight), vec![turned(1.0, Modifiers::NONE)], typed("7"), press(Key::Enter)] {
            trial.fixture.frame(events).settle();
            assert_eq!(trial.value(), Mixed::Mixed, "{control:?}: {:?}", trial.kinds.borrow().kinds);
        }
        // A pair is no mixed value where one half is: its refused edit reports the pair as it was.
        if matches!(control, Control::RangeSlider | Control::PointPicker | Control::ThumbRow) {
            continue;
        }
        let changes = ["Update", "Commit", "Set"].map(|kind| trial.count(kind));
        assert_eq!(changes, [0, 0, 0], "{control:?}: {:?}", trial.kinds.borrow().kinds);
    }
}

/// A hook that gives a number that is not finite refuses the edit, whatever holds the number.
#[trial]
fn a_number_that_is_not_finite_is_refused() {
    for odd in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let values = Rc::new(RefCell::new((10.0, Some(20.0), (Mixed::Same(30.0), Mixed::Same(90.0)))));
        let held = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            let (single, optional, pair) = &mut *held.borrow_mut();
            Slider::new(Bind::bound(single), 0.0..=100.0).label("One").before_edit(move |_| EditReply::Use(odd)).show(ui);
            NumberField::new("Two", Bind::bound(optional)).id_salt("two").before_edit(move |_| EditReply::Use(Some(odd))).show(ui);
            RangeSlider::new(Bind::bound(pair), 0.0..=100.0)
                .label("Three")
                .before_edit(move |edit| EditReply::Use((Mixed::Same(odd), edit.new.1)))
                .show(ui);
        });
        fixture.settle();
        for _ in 0..4 {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        }
        assert_eq!(*values.borrow(), (10.0, Some(20.0), (Mixed::Same(30.0), Mixed::Same(90.0))), "{odd}");
    }
}

fn even(value: &Option<f64>) -> Validity<Option<f64>> {
    if value.is_some_and(|value| value % 2.0 == 0.0) { Validity::Ok } else { Validity::Refuse(Message::new("Odd")) }
}

/// A change a hook refuses leaves the validity of the value that stays.
#[trial]
fn a_refused_step_keeps_the_values_own_validity() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let heard = seen.clone();
    let mut now = Some(11.0);
    let mut fixture = Fixture::new(move |ui| {
        let out = NumberField::new("Size", Bind::bound(&mut now).check(even)).id_salt("size").before_edit(|_| EditReply::Refuse).show(ui);
        heard.borrow_mut().push(matches!(out.edit.validity, Validity::Refuse(_)));
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(seen.borrow().iter().all(|refused| *refused), "{:?}", seen.borrow());
}

/// Refuses past 40, but for the other half of a pair, which stays near 90.
fn to_forty(value: f64) -> Option<f64> {
    (value <= 40.0 || value >= 85.0).then_some(value)
}

/// A slider field whose own rule refuses past 40.
fn slider_field_to_forty(ui: &mut Ui, value: &mut f64) -> Vec<EditEvent<f64>> {
    let out = SliderField::new("Size", Bind::bound(value), 0.0..=100.0).before_edit(|edit| reply(to_forty(*edit.new))).show(ui);
    out.edit.events.iter().cloned().collect()
}

/// A drag let go in the frame that moves it to a refused value keeps the last value the rule let through, as one that
/// rests there first does.
#[trial]
fn a_release_at_a_refused_value_keeps_the_drag() {
    for control in CONTROLS {
        if matches!(control, Control::PopupSliderOfArea | Control::SliderField | Control::StackedSliderField) {
            continue;
        }
        let mut trial = Trial::new(control, Mixed::Same(10.0), to_forty);
        trial.press();
        for share in [0.1, 0.2] {
            trial.fixture.frame(vec![moved(trial.from + trial.along * share)]).idle(2);
        }
        let last = trial.value();
        assert_ne!(last, Mixed::Same(10.0), "{control:?}");
        trial.fixture.frame(vec![moved(trial.from + trial.along * 0.7), button(trial.from + trial.along * 0.7, false)]).settle();
        if control == Control::RestoringPopupSlider {
            trial.fixture.key(Key::Enter, Modifiers::NONE).settle();
        }
        assert_eq!((trial.value(), trial.count("Cancel")), (last, 0), "{control:?}: {:?}", trial.kinds.borrow().kinds);
    }
}

/// The same for a rule on a control that shows the slider and adopts its edits.
#[trial]
fn a_release_at_a_refused_value_keeps_the_drag_of_a_slider_field() {
    let (value, heard) = (Rc::new(RefCell::new(10.0)), Rc::new(RefCell::new(Vec::new())));
    let (held, events) = (value.clone(), heard.clone());
    let mut fixture = Fixture::new(move |ui| events.borrow_mut().extend(slider_field_to_forty(ui, &mut held.borrow_mut())));
    fixture.settle();
    let rect = fixture.by_role(Role::SLIDER).first().expect("the slider").rect;
    let at = |share: f32| rect.lerp_inside(vec2(share, 0.5));
    fixture.frame(vec![moved(at(0.1))]).frame(vec![button(at(0.1), true)]).frame(vec![moved(at(0.2))]).frame(vec![moved(at(0.3))]);
    let last = *value.borrow();
    assert!((20.0..=40.0).contains(&last), "{last}");
    fixture.frame(vec![moved(at(0.7)), button(at(0.7), false)]).settle();
    assert_eq!(*value.borrow(), last, "{:?}", heard.borrow());
}

/// A typed value that a rule on the control around the field refuses gives back the value from before the edit, also when
/// one frame holds the whole click that ends it: a click is no drag.
#[trial]
fn a_click_that_ends_a_refused_typed_value_restores_the_start() {
    for unit_select in [false, true] {
        let value = Rc::new(RefCell::new(Some(10.0)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.borrow_mut();
            if unit_select {
                let units = [Entry::new(UnitKind::Points, "pt")];
                let field = UnitSelect::new("Size", Bind::bound(&mut *now), Bind::given(UnitKind::Points), &units);
                field.before_edit(|edit| reply(edit.new.map_or(Some(None), |new| to_forty(new).map(Some)))).show(ui);
            } else {
                let mut number = now.unwrap_or_default();
                slider_field_to_forty(ui, &mut number);
                *now = Some(number);
            }
        });
        fixture.settle();
        let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).settle();
        for (text, expected) in [("4", 4.0), ("2", 4.0)] {
            fixture.frame(typed(text)).settle();
            assert_eq!(*value.borrow(), Some(expected), "unit select: {unit_select}, {text}");
        }
        let away = field.rect.center() + vec2(0.0, 200.0);
        fixture.frame(vec![moved(away), button(away, true), button(away, false)]).settle();
        assert_eq!(*value.borrow(), Some(10.0), "unit select: {unit_select}");
        if unit_select {
            continue;
        }
        // The click that ends the text is one on the slider, at a value the rule refuses too.
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).settle();
        fixture.frame(typed("4")).settle().frame(typed("2")).settle();
        let track = fixture.by_role(Role::SLIDER).first().expect("the slider").rect.lerp_inside(vec2(0.8, 0.5));
        fixture.frame(vec![moved(track), button(track, true), button(track, false)]).settle();
        assert_eq!(*value.borrow(), Some(10.0), "on the slider");
    }
}

/// A drag on a field's side label let go at a refused value keeps the last value the rule let through.
#[trial]
fn a_release_at_a_refused_value_keeps_the_drag_of_a_label() {
    let value = Rc::new(RefCell::new(Some(10.0)));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        Field::new("Size").side(SideLabel::new().scrub(true)).show(ui, |ui, _| {
            let field = NumberField::new("Size", Bind::bound(&mut *now)).scrub_by_label();
            field.before_edit(|edit| reply(edit.new.map_or(Some(None), |new| to_forty(new).map(Some)))).show(ui);
        });
    });
    fixture.settle();
    let at = fixture.by_role(Role::LABEL).first().expect("the side label").center();
    fixture.drag_hold_at(at, vec2(12.0, 0.0));
    let last = *value.borrow();
    assert!(last.is_some_and(|last| last > 10.0 && last <= 40.0), "{last:?}");
    let far = at + vec2(60.0, 0.0);
    fixture.frame(vec![moved(far), button(far, false)]).settle();
    assert_eq!(*value.borrow(), last);
}

/// A screen reader's value beside an arrow key of the same frame: each edit says what made it.
#[trial]
fn a_value_set_beside_a_key_is_assistive() {
    let asked = Log::new();
    let heard = asked.clone();
    let mut value = 10.0;
    let mut fixture = Fixture::new(move |ui| {
        let heard = heard.clone();
        let hook = move |edit: &EditAsk<'_, f64>| {
            heard.push((edit.cause, *edit.new));
            if edit.cause == EditCause::Assistive { EditReply::Refuse } else { EditReply::Accept }
        };
        Slider::new(Bind::bound(&mut value), 0.0..=100.0).label("Size").before_edit(hook).show(ui);
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).settle();
    let id = fixture.focused_stop().expect("the slider").0;
    asked.take();
    fixture.frame([press(Key::ArrowRight), vec![set_value(id, 50.0)]].concat()).settle();
    assert_eq!(asked.take(), [(EditCause::Key, 11.0), (EditCause::Assistive, 50.0)]);
}

/// Text a screen reader sets or inserts is no typing.
#[trial]
fn text_a_screen_reader_gives_is_assistive() {
    let asked = Log::new();
    let heard = asked.clone();
    let mut text = "a".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let heard = heard.clone();
        let field = TextField::new("Name", Bind::bound(&mut text)).id_salt("name");
        let _ = field
            .before_edit(move |edit| {
                heard.push(edit.cause);
                EditReply::Accept
            })
            .show(ui);
    });
    fixture.settle();
    let at = fixture.by_label("Name").expect("the field");
    fixture.click(&at).settle();
    let id = fixture.focused_stop().expect("the field").0;
    for (action, events) in
        [("typing", typed("b")), ("set", vec![access_text(id, Action::SetValue)]), ("insert", vec![access_text(id, Action::ReplaceSelectedText)])]
    {
        fixture.frame(events).settle();
        let causes = asked.take();
        let expected = if action == "typing" { EditCause::Typing } else { EditCause::Assistive };
        assert!(!causes.is_empty() && causes.iter().all(|cause| *cause == expected), "{action}: {causes:?}");
    }
}

/// A step says the modifiers of its own key press, also when Shift is up again before the frame ends.
#[trial]
fn a_step_says_the_modifiers_of_its_press() {
    let asked = Log::new();
    let heard = asked.clone();
    let (mut fixture, _) = focused(10.0, move |field| {
        let heard = heard.clone();
        field.step(1.0).before_edit(move |edit| {
            heard.push((edit.step, edit.mods.shift));
            EditReply::Accept
        })
    });
    let key = |pressed, modifiers| egui::Event::Key { key: Key::ArrowUp, physical_key: None, pressed, repeat: false, modifiers };
    fixture.frame(vec![key(true, Modifiers::SHIFT), key(false, Modifiers::NONE)]).settle();
    assert_eq!(asked.take(), [(Some(10.0), true)]);
}

/// A wheel turn with Shift says so, also when a plain arrow key of the same frame is read before the turn's value applies.
#[trial]
fn a_wheel_turn_beside_a_key_keeps_its_modifiers() {
    let asked = Log::new();
    let (value, heard) = (Rc::new(RefCell::new(50.0)), asked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut now, heard) = (value.borrow_mut(), heard.clone());
        let slider = Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size").before_edit(move |edit| {
            heard.push((edit.cause, edit.mods.shift));
            EditReply::Accept
        });
        slider.show(ui);
    });
    fixture.settle();
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the slider");
    fixture.click(&slider).settle();
    fixture.frame(vec![moved(slider.rect.center())]).settle();
    asked.take();
    let key = egui::Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    fixture.frame(vec![turned(1.0, Modifiers::SHIFT), key]).settle();
    let asked = asked.take();
    let turns: Vec<_> = asked.iter().filter(|(cause, _)| *cause == EditCause::Wheel).collect();
    assert!(!turns.is_empty() && turns.iter().all(|(_, shift)| *shift), "{asked:?}");
    assert!(asked.contains(&(EditCause::Key, false)), "{asked:?}");
}

/// A rule that comes back at the end of a drag it did not see refuses it to the drag's own start, not to a value it let
/// through in the drag before.
#[trial]
fn a_refused_release_keeps_no_value_of_an_earlier_drag() {
    let (value, ruled) = (Rc::new(RefCell::new(10.0)), Rc::new(Cell::new(true)));
    let (held, rule) = (value.clone(), ruled.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.borrow_mut();
        let slider = Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size");
        if rule.get() {
            slider.before_edit(|edit| reply(to_forty(*edit.new))).show(ui)
        } else {
            slider.show(ui)
        };
    });
    fixture.settle();
    let rect = fixture.by_role(Role::SLIDER).first().expect("the slider").rect;
    let at = |share: f32| rect.lerp_inside(vec2(share, 0.5));
    let mut drag = |rules: bool, to: f32| {
        ruled.set(rules);
        fixture.frame(vec![moved(at(0.1))]).frame(vec![button(at(0.1), true)]).frame(vec![moved(at(0.2))]).frame(vec![moved(at(to))]);
        let last = *value.borrow();
        ruled.set(!rules);
        fixture.frame(vec![button(at(to), false)]).settle();
        (last, value.replace(10.0))
    };
    let (dragged, _) = drag(true, 0.3);
    assert!((20.0..=40.0).contains(&dragged), "{dragged}");
    let (dragged, released) = drag(false, 0.6);
    assert!(dragged > 40.0, "{dragged}");
    assert_eq!(released, 10.0);
}

/// A swipe with Shift that ends in the frame a plain one begins: each steps the value apart and says its own modifiers.
#[trial]
fn two_turns_of_a_frame_say_their_own_modifiers() {
    let asked = Log::new();
    let (value, heard) = (Rc::new(RefCell::new(50.0)), asked.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut now, heard) = (value.borrow_mut(), heard.clone());
        let slider = Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size").before_edit(move |edit| {
            heard.push(edit.mods.shift);
            EditReply::Accept
        });
        slider.show(ui);
    });
    fixture.settle();
    let slider = *fixture.by_role(Role::SLIDER).first().expect("the slider");
    fixture.click(&slider).settle();
    fixture.frame(vec![moved(slider.rect.center())]).settle();
    asked.take();
    let swipe = |phase, modifiers| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, 80.0),
        phase,
        modifiers,
        source: egui::MouseWheelSource::Wheel,
    };
    fixture.frame(vec![swipe(egui::TouchPhase::End, Modifiers::SHIFT), swipe(egui::TouchPhase::Move, Modifiers::NONE)]).settle();
    let mut asked = asked.take();
    asked.dedup();
    assert_eq!(asked, [true, false]);
}

/// A rule that depends on the value before decides once on the last value of a drag, whether or not the release comes in
/// the same frame.
#[trial]
fn a_release_in_the_frame_of_the_last_move_is_not_asked_about_twice() {
    let released = |together: bool| {
        let value = Rc::new(RefCell::new(10.0));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.borrow_mut();
            let slider = Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size");
            slider.before_edit(|edit| EditReply::Use(edit.new.min(edit.old.copied().unwrap_or_default() + 5.0))).show(ui);
        });
        fixture.settle();
        let rect = fixture.by_role(Role::SLIDER).first().expect("the slider").rect;
        let at = |share: f32| rect.lerp_inside(vec2(share, 0.5));
        fixture.frame(vec![moved(at(0.1))]).frame(vec![button(at(0.1), true)]).frame(vec![moved(at(0.3))]);
        if together {
            fixture.frame(vec![moved(at(0.8)), button(at(0.8), false)]);
        } else {
            fixture.frame(vec![moved(at(0.8))]).frame(vec![button(at(0.8), false)]);
        }
        fixture.settle();
        *value.borrow()
    };
    assert_eq!(released(true), released(false));
}

/// The end of an edit comes to the same value in the frame of the last proposal as in a later one, whatever the rule
/// makes of that proposal: a refused typed value gives back the start, a refused drag its last allowed value.
#[trial]
fn an_edit_ends_alike_in_the_frame_of_its_last_value() {
    type NumberRule = fn(f64) -> EditReply<f64>;
    let rules: [(&str, NumberRule, f64); 3] = [
        ("accepts", |_| EditReply::Accept, 42.0),
        ("corrects", |new| EditReply::Use(new.min(40.0)), 40.0),
        ("refuses", |new| if new <= 40.0 { EditReply::Accept } else { EditReply::Refuse }, 10.0),
    ];
    for (name, rule, typed_to) in rules {
        let ended = |way: &str, together: bool| {
            let drag = way == "dragged";
            let value = Rc::new(RefCell::new(10.0));
            let held = value.clone();
            let mut fixture = Fixture::new(move |ui| {
                let mut now = held.borrow_mut();
                if drag {
                    Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size").before_edit(move |edit| rule(*edit.new)).show(ui);
                } else {
                    let mut number = Some(*now);
                    let field = NumberField::new("Size", Bind::bound(&mut number));
                    let rule = move |new: f64| match rule(new) {
                        EditReply::Use(new) => EditReply::Use(Some(new)),
                        EditReply::Refuse => EditReply::Refuse,
                        _ => EditReply::Accept,
                    };
                    field.before_edit(move |edit| edit.new.map_or(EditReply::Accept, rule)).show(ui);
                    *now = number.unwrap_or_default();
                }
            });
            fixture.settle();
            let (last, end) = if drag {
                let rect = fixture.by_role(Role::SLIDER).first().expect("the slider").rect;
                let at = |share: f32| rect.lerp_inside(vec2(share, 0.5));
                fixture.frame(vec![moved(at(0.1))]).frame(vec![button(at(0.1), true)]).frame(vec![moved(at(0.3))]);
                (vec![moved(at(0.8))], vec![button(at(0.8), false)])
            } else {
                let field = *fixture.by_role(Role::SPIN_BUTTON).first().expect("the field");
                fixture.click(&field).settle();
                if way == "typed in a wheel run" {
                    fixture.frame(vec![moved(field.rect.center())]).settle().frame(vec![turned(1.0, Modifiers::NONE)]);
                    assert!(*value.borrow() > 10.0, "the turn steps the field");
                }
                fixture.key(Key::A, Modifiers::COMMAND).frame(typed("4"));
                (typed("2"), press(Key::Enter))
            };
            if together {
                fixture.frame([last, end].concat());
            } else {
                fixture.frame(last).frame(end);
            }
            fixture.settle();
            *value.borrow()
        };
        for way in ["typed", "typed in a wheel run"] {
            assert_eq!((ended(way, true), ended(way, false)), (typed_to, typed_to), "{way}, a rule that {name}");
        }
        let (together, apart) = (ended("dragged", true), ended("dragged", false));
        assert_eq!(together, apart, "dragged, a rule that {name}");
        assert!(if name == "accepts" { together > 40.0 } else { (20.0..=40.0).contains(&together) }, "dragged, a rule that {name}: {together}");
    }
}

/// A turn of the wheel that runs into a refused value stays at the last one the rule let through, whether its end comes
/// in the frame of that value or later.
#[trial]
fn a_wheel_turn_that_ends_at_a_refused_value_keeps_the_last_one() {
    let turn = |together: bool| {
        let value = Rc::new(RefCell::new(10.0));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.borrow_mut();
            let slider = Slider::new(Bind::bound(&mut *now), 0.0..=100.0).label("Size");
            slider.before_edit(|edit| if *edit.new < 15.0 { EditReply::Accept } else { EditReply::Refuse }).show(ui);
        });
        fixture.settle();
        let slider = *fixture.by_role(Role::SLIDER).first().expect("the slider");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        fixture.frame(vec![moved(slider.rect.center())]).settle();
        let swipe = |points: f32, phase| egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, points),
            phase,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        };
        fixture.frame(vec![swipe(80.0, egui::TouchPhase::Move)]);
        let first = *value.borrow();
        assert!(first > 10.0 && first < 15.0, "{first}");
        if together {
            fixture.frame(vec![swipe(400.0, egui::TouchPhase::End)]);
        } else {
            fixture.frame(vec![swipe(400.0, egui::TouchPhase::Move)]).frame(vec![swipe(0.0, egui::TouchPhase::End)]);
        }
        fixture.settle();
        (first, *value.borrow())
    };
    for together in [false, true] {
        let (first, last) = turn(together);
        assert_eq!(first, last, "together: {together}");
    }
}

fn access_text(id: egui::Id, action: Action) -> egui::Event {
    let request = ActionRequest { action, target_tree: TreeId::ROOT, target_node: id.accesskit_id(), data: Some(ActionData::Value("cd".into())) };
    egui::Event::AccessKitActionRequest(request)
}
