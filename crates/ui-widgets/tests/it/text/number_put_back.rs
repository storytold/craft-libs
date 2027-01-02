//! What puts a live number field's value back: Escape during a wheel run, emptying the typed text, and Enter on text that
//! is no number. A host that edits two numbers with one field gives each its own number back while the text is empty or
//! refused. A step, a picked preset and a number that an assistive tool sets end the text.

use craft_behavior::{CancelReason, EditEvent, GESTURE_GAP, Mixed};
use craft_ui::contract::{Bind, Entry, Props as _, Show as _, Validity};
use craft_ui::runtime::env::{Message, RootEnv};
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberLook, NumberOutput, NumberPick, StepArrows};
use egui::{Event, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Ui, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const START: f64 = 50.0;

type Seen = Rc<RefCell<Vec<EditEvent<Option<f64>>>>>;

/// A field bound to `value` with the focus in it and the pointer over it, and the edit events it reports from then on.
fn focused_field(root: RootEnv, look: NumberLook) -> (Fixture, Rc<Cell<Option<f64>>>, Seen) {
    let value = Rc::new(Cell::new(Some(START)));
    let seen = Seen::default();
    let (held, events) = (value.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let out = NumberField::new("Opacity", Bind::bound(&mut now)).id_salt("opacity").range(0.0..=100.0).unit("pt").show(ui);
        events.borrow_mut().extend(out.edit.events.iter().cloned());
        held.set(now);
    });
    fixture.root(root).root_value(look);
    fixture.settle();
    let at = focus(&mut fixture);
    fixture.frame(vec![moved(at)]);
    seen.borrow_mut().clear();
    (fixture, value, seen)
}

/// Clicks into the field and returns the point clicked.
fn focus(fixture: &mut Fixture) -> Pos2 {
    let field = fixture.by_label("Opacity").expect("the field");
    fixture.click(&field).settle();
    field.rect.center()
}

fn is_commit(event: &EditEvent<Option<f64>>) -> bool {
    matches!(event, EditEvent::Commit { .. } | EditEvent::Set { .. })
}

/// Escape during a wheel run over a focused field puts the value from before the run back and commits nothing, where
/// Escape also takes the field's focus (`RootEnv::escape_leaves_fields`) and where the field keeps it. The notches
/// left in that wheel gesture change nothing; the next gesture steps the value again.
#[trial]
fn escape_during_a_wheel_run_puts_the_value_back() {
    for leaves in [false, true] {
        let mut root = RootEnv::new();
        root.escape_leaves_fields = leaves;
        let (mut fixture, value, seen) = focused_field(root, NumberLook::default());
        for _ in 0..2 {
            fixture.frame(vec![wheel_lines(1.0)]);
        }
        assert!(value.get() > Some(START), "leaves {leaves}: the notches moved the value: {:?}", value.get());

        fixture.key(Key::Escape, Modifiers::NONE);
        assert_eq!(value.get(), Some(START), "leaves {leaves}: Escape puts the value back");
        assert!(
            seen.borrow().iter().any(|event| matches!(
                event,
                EditEvent::Cancel { reason: CancelReason::Escape, before: Some(Mixed::Same(Some(before))), .. } if *before == START
            )),
            "leaves {leaves}: the run is canceled with the value from before it: {:?}",
            seen.borrow()
        );
        assert_eq!(fixture.focused().is_none(), leaves, "leaves {leaves}: Escape gives up the focus only when asked");

        fixture.frame(vec![wheel_lines(1.0)]);
        assert_eq!(value.get(), Some(START), "leaves {leaves}: the rest of the wheel gesture changes nothing");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(value.get(), Some(START), "leaves {leaves}: the gesture's end changes nothing");
        assert!(!seen.borrow().iter().any(is_commit), "leaves {leaves}: nothing commits: {:?}", seen.borrow());

        let at = focus(&mut fixture);
        fixture.frame(vec![moved(at)]);
        fixture.frame(vec![wheel_lines(1.0)]);
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert!(value.get() > Some(START), "leaves {leaves}: the next gesture steps the value: {:?}", value.get());
        assert!(seen.borrow().iter().any(is_commit), "leaves {leaves}: and commits it: {:?}", seen.borrow());
    }
}

/// Momentum that resumes a trackpad swipe after Escape canceled its run changes nothing.
#[trial]
fn momentum_after_escape_changes_nothing() {
    let swipe = |dy: f32, phase: TouchPhase, source: MouseWheelSource| Event::MouseWheel {
        unit: MouseWheelUnit::Point,
        delta: Vec2::new(0.0, dy),
        phase,
        modifiers: Modifiers::NONE,
        source,
    };
    let (mut fixture, value, seen) = focused_field(RootEnv::new(), NumberLook::default());
    fixture.frame(vec![swipe(40.0, TouchPhase::Start, MouseWheelSource::Trackpad)]);
    fixture.frame(vec![swipe(40.0, TouchPhase::Move, MouseWheelSource::Trackpad)]);
    assert_ne!(value.get(), Some(START), "the swipe moved the value");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(vec![swipe(0.0, TouchPhase::End, MouseWheelSource::Trackpad)]);
    for _ in 0..3 {
        fixture.frame(vec![swipe(40.0, TouchPhase::Move, MouseWheelSource::Momentum)]);
    }
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), Some(START), "the value from before the swipe stays");
    assert!(!seen.borrow().iter().any(is_commit), "nothing commits: {:?}", seen.borrow());
}

/// Emptying typed text that applied as it was typed puts back the value from before the typing until a commit, so a
/// host that commits the preview itself keeps no deleted number. In the inline look the unit stays in the text, and
/// the unit alone counts as empty. The commit still makes the field blank.
#[trial]
fn emptying_a_live_draft_puts_back_the_value_from_before_the_typing() {
    for look in [NumberLook::default(), NumberLook::Inline] {
        let (mut fixture, value, seen) = focused_field(RootEnv::new(), look);
        let field = fixture.by_label("Opacity").expect("the field");
        let shown = fixture.tree().value_of(field.node).unwrap_or_default().to_owned();
        // To the number's end, and over both its digits: the inline unit after it stays.
        fixture.key(Key::Home, Modifiers::NONE).settle();
        for _ in 0..2 {
            fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
        }
        fixture.type_text("7").settle();
        assert_eq!(value.get(), Some(7.0), "{look:?}: the typed number applies as typed, over {shown:?}");
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(START), "{look:?}: the emptied field puts the value back");
        assert!(!seen.borrow().iter().any(is_commit), "{look:?}: nothing has committed: {:?}", seen.borrow());
        fixture.type_text("8").settle();
        assert_eq!(value.get(), Some(8.0), "{look:?}: typing goes on from the empty text");
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), None, "{look:?}: Enter commits the empty text");
    }
}

/// Emptying a field nothing was typed into reports no edit before the commit.
#[trial]
fn emptying_an_untouched_value_previews_nothing() {
    let (mut fixture, value, seen) = focused_field(RootEnv::new(), NumberLook::default());
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(value.get(), Some(START), "the value stays until the commit");
    assert!(seen.borrow().is_empty(), "no gesture begins: {:?}", seen.borrow());
}

/// The numbers of a [`Pair`] before any edit.
const PAIR: [f64; 2] = [START, 80.0];

/// Two numbers that one field edits: a number from the field goes to both, and each has its own again while the
/// field is empty and after a cancel.
struct Pair {
    numbers: [f64; 2],
    /// The numbers from before the running gesture.
    starts: [f64; 2],
    /// What the field last said of its text ([`NumberOutput::empty_draft`]).
    is_empty: bool,
    /// The field, which has the step halves as its parts.
    id: Id,
}

impl Pair {
    fn seen(&self) -> ([f64; 2], bool) {
        (self.numbers, self.is_empty)
    }
}

/// Shows the field "Opacity" over a value.
type ShowField = fn(&mut Ui, Bind<'_, Option<f64>>) -> NumberOutput;

/// A field over a [`Pair`], whose value is what `shown` makes of the two numbers, with the focus in it and the pointer
/// over it. Another field stands below it.
fn pair_field(look: NumberLook, shown: fn([f64; 2]) -> Mixed<Option<f64>>) -> (Fixture, Rc<RefCell<Pair>>) {
    pair_of(look, shown, |ui, value| NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).unit("pt").show(ui))
}

/// [`pair_field`] with the field that `field` shows.
fn pair_of(look: NumberLook, shown: fn([f64; 2]) -> Mixed<Option<f64>>, field: ShowField) -> (Fixture, Rc<RefCell<Pair>>) {
    let pair = Rc::new(RefCell::new(Pair { numbers: PAIR, starts: PAIR, is_empty: false, id: Id::NULL }));
    let held = pair.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut pair = held.borrow_mut();
        let out = field(ui, Bind::given(shown(pair.numbers)));
        NumberField::new("Angle", Bind::<Option<f64>>::given(Some(0.0))).id_salt("angle").show(ui);
        pair.is_empty = out.empty_draft;
        pair.id = out.edit.response.id;
        for event in out.edit.events.filter_map_or_cancel(|number| number) {
            match event {
                EditEvent::Begin { .. } => pair.starts = pair.numbers,
                EditEvent::Update { .. } if pair.is_empty => pair.numbers = pair.starts,
                EditEvent::Cancel { .. } => pair.numbers = pair.starts,
                EditEvent::Update { value, .. } | EditEvent::Commit { after: value, .. } | EditEvent::Set { after: value, .. } => {
                    pair.numbers = [value; 2];
                }
                _ => {}
            }
        }
    });
    fixture.root_value(look);
    fixture.settle();
    let at = focus(&mut fixture);
    fixture.frame(vec![moved(at)]);
    (fixture, pair)
}

/// The first number, for a field that shows it for both.
fn first(numbers: [f64; 2]) -> Mixed<Option<f64>> {
    Mixed::Same(Some(numbers[0]))
}

/// The number that both have, or mixed while they differ.
fn shared(numbers: [f64; 2]) -> Mixed<Option<f64>> {
    if numbers[0] == numbers[1] { first(numbers) } else { Mixed::Mixed }
}

/// Selects the first `digits` characters of the text: an inline unit after them stays out of the selection.
fn select_digits(fixture: &mut Fixture, digits: usize) {
    fixture.key(Key::Home, Modifiers::NONE).settle();
    for _ in 0..digits {
        fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    }
}

/// Each number has its own value again in every pass in which the text is empty, also where the deleted number is the
/// one from before the typing, and a number typed next goes to both again.
#[trial]
fn an_empty_field_gives_each_number_of_a_pair_its_own_value_back() {
    for look in [NumberLook::default(), NumberLook::Inline] {
        let (mut fixture, pair) = pair_field(look, first);
        select_digits(&mut fixture, 2);
        for (typed, number) in [("5", 5.0), ("50", START), ("7", 7.0)] {
            fixture.type_text(typed).settle();
            assert_eq!(pair.borrow().seen(), ([number; 2], false), "{look:?}: {typed} goes to both");
            select_digits(&mut fixture, typed.len());
            fixture.key(Key::Backspace, Modifiers::NONE);
            assert_eq!(pair.borrow().seen(), (PAIR, true), "{look:?}: {typed} is deleted");
            fixture.idle(3);
            assert_eq!(pair.borrow().seen(), (PAIR, true), "{look:?}: the text stays empty");
        }
    }
}

/// Enter, Escape and a focus loss end the edit of an empty field, and each number keeps its own value, whether a number
/// was typed before the text was deleted or not.
#[trial]
fn a_field_left_empty_keeps_each_number_of_a_pair() {
    for typed in ["", "5"] {
        for end in [Key::Enter, Key::Escape, Key::Tab] {
            let (mut fixture, pair) = pair_field(NumberLook::default(), first);
            select_digits(&mut fixture, 2);
            if !typed.is_empty() {
                fixture.type_text(typed).settle();
            }
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().seen(), (PAIR, true), "{typed:?}, {end:?}: the empty field");
            fixture.key(end, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().seen(), (PAIR, false), "{typed:?}, {end:?}: the edit has ended");
        }
    }
}

/// Enter on text that is no number gives each number of a pair its own value back. The text stays for the user to
/// correct, and a number read from it goes to both again. Until Enter, the last number that was read stays.
#[trial]
fn enter_on_text_that_is_no_number_gives_each_number_of_a_pair_its_own_value_back() {
    for look in [NumberLook::default(), NumberLook::Inline] {
        let (mut fixture, pair) = pair_field(look, first);
        select_digits(&mut fixture, 2);
        fixture.type_text("5").settle();
        fixture.type_text("x").settle();
        assert_eq!(pair.borrow().seen(), ([5.0; 2], false), "{look:?}: the last number that was read stays");
        fixture.key(Key::Enter, Modifiers::NONE);
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{look:?}: Enter refuses the text");
        fixture.idle(3);
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{look:?}: the refused text stays");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{look:?}: a second Enter changes nothing");

        select_digits(&mut fixture, 2);
        fixture.type_text("6").settle();
        assert_eq!(pair.borrow().seen(), ([6.0; 2], false), "{look:?}: the corrected text goes to both");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), ([6.0; 2], false), "{look:?}: and Enter commits it");
    }
}

/// How a user leaves a field.
type Leave = fn(&mut Fixture);

const LEAVES: [(&str, Leave); 3] = [
    ("Escape", |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    }),
    ("Tab", |fixture| {
        fixture.key(Key::Tab, Modifiers::NONE);
    }),
    ("a click elsewhere", |fixture| {
        let other = fixture.by_label("Angle").expect("the other field");
        fixture.click(&other);
    }),
];

/// A field left with text that is no number keeps each number of a pair, whether Enter refused the text before or not.
#[trial]
fn a_field_left_with_text_that_is_no_number_keeps_each_number_of_a_pair() {
    for (name, leave) in LEAVES {
        for entered in [false, true] {
            let (mut fixture, pair) = pair_field(NumberLook::default(), first);
            select_digits(&mut fixture, 2);
            fixture.type_text("5").settle();
            fixture.type_text("x").settle();
            if entered {
                fixture.key(Key::Enter, Modifiers::NONE).settle();
            }
            assert_eq!(pair.borrow().seen(), (if entered { PAIR } else { [5.0; 2] }, entered), "{name}, entered {entered}: the open text");
            leave(&mut fixture);
            fixture.settle();
            assert_eq!(pair.borrow().seen(), (PAIR, false), "{name}, entered {entered}: the edit has ended");
        }
    }
}

/// A refused number is no edit: Enter puts the value back, and nothing commits when the field is left.
#[trial]
fn a_refused_number_commits_nothing() {
    for (typed, refused) in [("7", "x"), ("7", "*"), ("", "x")] {
        let (mut fixture, value, seen) = focused_field(RootEnv::new(), NumberLook::default());
        select_digits(&mut fixture, 2);
        for text in [typed, refused].into_iter().filter(|text| !text.is_empty()) {
            fixture.type_text(text).settle();
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(START), "{typed:?} then {refused:?}: Enter puts the value back");
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(value.get(), Some(START), "{typed:?} then {refused:?}: the value stays when the field is left");
        assert!(typed.is_empty() || !seen.borrow().is_empty(), "{typed:?} then {refused:?}: the typing reports its edits");
        assert!(!seen.borrow().iter().any(is_commit), "{typed:?} then {refused:?}: nothing commits: {:?}", seen.borrow());
    }
}

/// A field that applies typed text on Enter, over different numbers or over one, changes no number for text that is no
/// number. The corrected number goes to both.
#[trial]
fn refused_text_that_waits_for_enter_changes_no_number() {
    let waiting: ShowField = |ui, value| NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).commit_typed(true).show(ui);
    let over_different = pair_field(NumberLook::default(), shared);
    for (name, (mut fixture, pair)) in [("different numbers", over_different), ("one number", pair_of(NumberLook::default(), first, waiting))] {
        fixture.key(Key::A, Modifiers::COMMAND).type_text("x").settle();
        assert_eq!(pair.borrow().seen(), (PAIR, false), "{name}: the text waits for Enter");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{name}: Enter refuses the text");
        fixture.key(Key::A, Modifiers::COMMAND).type_text("6").settle();
        assert_eq!(pair.borrow().seen(), (PAIR, false), "{name}: the corrected text waits for Enter");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), ([6.0; 2], false), "{name}: Enter applies it to both");
    }
}

/// A number that an assistive tool sets over refused text goes to both numbers of a pair and ends the text, also where
/// it is the number from before the typing.
#[trial]
fn a_set_number_ends_refused_text() {
    for set in [START, 60.0] {
        let (mut fixture, pair) = pair_field(NumberLook::default(), first);
        select_digits(&mut fixture, 2);
        fixture.type_text("5").settle();
        fixture.type_text("x").settle().key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{set}: Enter refuses the text");
        act(&mut fixture, AccessActionKind::SetValue(set));
        fixture.settle();
        assert_eq!(pair.borrow().seen(), ([set; 2], false), "{set}: the set number goes to both");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), ([set; 2], false), "{set}: Enter changes nothing");
    }
}

/// A step over an empty field gives both numbers its value. That holds for a wheel turn that goes back to the number
/// from before the typing too.
#[trial]
fn a_step_over_an_empty_field_goes_to_both_numbers_of_a_pair() {
    let emptied = || {
        let (mut fixture, pair) = pair_field(NumberLook::default(), first);
        select_digits(&mut fixture, 2);
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "the empty field");
        (fixture, pair)
    };

    let (mut fixture, pair) = emptied();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    let (stepped, is_empty) = pair.borrow().seen();
    assert_eq!(stepped[0], stepped[1], "the arrow key's number goes to both");
    assert_ne!(stepped[1], PAIR[1], "the second number took it");
    assert!(!is_empty, "the field shows the stepped number");

    let (mut fixture, pair) = emptied();
    fixture.frame(vec![wheel_lines(1.0)]);
    let (stepped, is_empty) = pair.borrow().seen();
    assert!(stepped[0] > START && !is_empty, "the wheel steps the value: {stepped:?}");
    assert_eq!(stepped[0], stepped[1], "the wheel's number goes to both");
    fixture.frame(vec![wheel_lines(-1.0)]);
    assert_eq!(pair.borrow().numbers, [START; 2], "the notch back goes to both");
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(pair.borrow().numbers, [START; 2], "the end of the wheel turn keeps it");
}

/// A field over two different numbers applies a typed number on Enter. Its empty text changes no number, and Enter
/// leaves it open.
#[trial]
fn an_empty_field_over_different_numbers_changes_none() {
    for end in [Key::Escape, Key::Tab] {
        let (mut fixture, pair) = pair_field(NumberLook::default(), shared);
        fixture.type_text("5").settle();
        assert_eq!(pair.borrow().seen(), (PAIR, false), "a typed number waits for Enter");
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "the empty field");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "Enter leaves the empty field open");
        fixture.key(end, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, false), "{end:?} ends the edit");
    }

    let (mut fixture, pair) = pair_field(NumberLook::default(), shared);
    fixture.type_text("5").settle();
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    fixture.type_text("6").key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(pair.borrow().seen(), ([6.0; 2], false), "a number typed after the empty text goes to both");
}

/// A binding whose check corrects the number from before the typing corrects it also where the empty field reports it.
/// The field says that its text is empty all the same, so each number has its own value again.
#[trial]
fn an_empty_field_gives_back_a_number_that_its_binding_corrects() {
    let (mut fixture, pair) = pair_of(NumberLook::default(), first, |ui, value| {
        let value = value.check(|number| if *number == Some(START) { Validity::Fix(Some(60.0)) } else { Validity::Ok });
        NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).show(ui)
    });
    select_digits(&mut fixture, 2);
    fixture.type_text("7").settle();
    assert_eq!(pair.borrow().seen(), ([7.0; 2], false), "the typed number goes to both");
    fixture.key(Key::Backspace, Modifiers::NONE);
    assert_eq!(pair.borrow().numbers, PAIR, "each number has its own value again");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(pair.borrow().seen(), (PAIR, false), "Enter keeps both");
}

/// Sends `action` to the field as an assistive tool does.
fn act(fixture: &mut Fixture, action: AccessActionKind) {
    let field = fixture.by_label("Opacity").expect("the field");
    fixture.access(action, &field);
}

/// A field from 0 to [`START`] with step halves and the preset [`START`]: at [`START`], a step up and the preset give it
/// the number that it has.
fn field_at_its_end(ui: &mut Ui, value: Bind<'_, Option<f64>>) -> NumberOutput {
    let presets = [Entry::new(NumberPick::Number(START), "Initial")];
    NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=START).step_arrows(StepArrows::Leading).presets(&presets).show(ui)
}

/// An edit of the field that has the given id.
type FieldEdit = fn(&mut Fixture, Id);

/// A set number, a step and a picked preset go to both numbers of a pair, also where the field has that number already.
/// The deleted text ends with them, so the Enter that follows changes nothing.
#[trial]
fn an_edit_to_the_same_number_ends_an_empty_field() {
    let edits: [(&str, FieldEdit); _] = [
        ("a set number", |fixture, _| act(fixture, AccessActionKind::SetValue(START))),
        ("an assistive step", |fixture, _| act(fixture, AccessActionKind::Increment)),
        ("a step half", |fixture, id| {
            let up = fixture.part_rect(id, NumberField::STEP_UP).expect("the up half");
            fixture.click_at(up.center());
        }),
        ("a step key", |fixture, _| {
            fixture.key(Key::ArrowUp, Modifiers::NONE);
        }),
        ("a preset", |fixture, _| {
            fixture.key(Key::ArrowDown, Modifiers::ALT).settle().key(Key::Enter, Modifiers::NONE);
        }),
    ];
    for typed in ["", "5"] {
        for (name, edit) in edits {
            let (mut fixture, pair) = pair_of(NumberLook::default(), first, field_at_its_end);
            select_digits(&mut fixture, 2);
            if !typed.is_empty() {
                fixture.type_text(typed).settle();
            }
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().seen(), (PAIR, true), "{name} after {typed:?}: the empty field");
            let id = pair.borrow().id;
            edit(&mut fixture, id);
            fixture.settle();
            assert_eq!(pair.borrow().seen(), ([START; 2], false), "{name} after {typed:?}: the number goes to both");
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().seen(), ([START; 2], false), "{name} after {typed:?}: Enter changes nothing");
        }
    }
}

/// A number that an assistive tool sets over two different numbers goes to both, and ends typed text that waits for
/// Enter as it ends deleted text.
#[trial]
fn a_set_number_ends_the_text_over_different_numbers() {
    for deletes in [false, true] {
        let (mut fixture, pair) = pair_field(NumberLook::default(), shared);
        fixture.type_text("5").settle();
        if deletes {
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
        }
        assert_eq!(pair.borrow().seen(), (PAIR, deletes), "the text changes no number");
        act(&mut fixture, AccessActionKind::SetValue(60.0));
        fixture.settle();
        assert_eq!(pair.borrow().seen(), ([60.0; 2], false), "deleted {deletes}: the set number goes to both");
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), ([60.0; 2], false), "deleted {deletes}: Enter changes nothing");
    }
}

/// A digit typed in the frame after an assistive tool sets a number over deleted text goes into the set number, as a digit
/// typed later does, also where the field has that number already.
#[trial]
fn a_digit_typed_right_after_a_set_number_goes_into_it() {
    let wide: ShowField = |ui, value| NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=1000.0).show(ui);
    for set in [START, 60.0] {
        for idle in [0, 3] {
            let (mut fixture, pair) = pair_of(NumberLook::default(), first, wide);
            select_digits(&mut fixture, 2);
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
            assert_eq!(pair.borrow().seen(), (PAIR, true), "{set} set, {idle} idle frames: the empty field");
            act(&mut fixture, AccessActionKind::SetValue(set));
            fixture.idle(idle).type_text("1").settle();
            assert_eq!(pair.borrow().seen(), ([100.0 + set; 2], false), "{set} set, {idle} idle frames: the digit is in front");
        }
    }
}

/// In a field that applies typed text on Enter, a number that an assistive tool sets ends the text that waits, also
/// where it is the number that the field has. A number that the binding refuses leaves the text open.
#[trial]
fn a_set_number_ends_text_that_waits_for_enter_unless_it_is_refused() {
    let waiting: ShowField = |ui, value| {
        let value = value.check(|number| if *number == Some(90.0) { Validity::Refuse(Message::new("Too high")) } else { Validity::Ok });
        NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).commit_typed(true).show(ui)
    };
    for (set, after) in [(START, START), (90.0, 7.0)] {
        let (mut fixture, pair) = pair_of(NumberLook::default(), first, waiting);
        select_digits(&mut fixture, 2);
        fixture.type_text("7").settle();
        assert_eq!(pair.borrow().seen(), (PAIR, false), "the typed number waits for Enter");
        act(&mut fixture, AccessActionKind::SetValue(set));
        fixture.settle().key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), ([after; 2], false), "Enter after the tool sets {set}");
    }
}

/// A picked preset ends text that waits for Enter also where the binding refuses the preset. Enter then applies neither
/// the text nor the preset.
#[trial]
fn a_refused_preset_ends_text_that_waits_for_enter() {
    let waiting: ShowField = |ui, value| {
        let presets = [Entry::new(NumberPick::Number(90.0), "Highest")];
        let value = value.check(|number| if *number == Some(90.0) { Validity::Refuse(Message::new("Too high")) } else { Validity::Ok });
        NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).commit_typed(true).presets(&presets).show(ui)
    };
    for deletes in [false, true] {
        let (mut fixture, pair) = pair_of(NumberLook::default(), first, waiting);
        select_digits(&mut fixture, 2);
        fixture.type_text("7").settle();
        if deletes {
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
        }
        assert_eq!(pair.borrow().seen(), (PAIR, deletes), "deleted {deletes}: the text waits for Enter");
        fixture.key(Key::ArrowDown, Modifiers::ALT).settle();
        assert!(fixture.by_label("Highest").is_some(), "deleted {deletes}: the presets open over the text");
        for pressed in ["the pick", "Enter in the field"] {
            fixture.key(Key::Enter, Modifiers::NONE).settle();
            assert!(fixture.by_label("Highest").is_none(), "deleted {deletes}: {pressed} leaves the presets closed");
            assert_eq!(pair.borrow().seen(), (PAIR, false), "deleted {deletes}: {pressed} changes no number");
        }
    }
}

/// A field whose binding refuses a number over [`START`].
fn field_refusing_more(ui: &mut Ui, value: Bind<'_, Option<f64>>) -> NumberOutput {
    let value = value.check(|number| match number {
        Some(number) if *number > START => Validity::Refuse(Message::new("Too high")),
        _ => Validity::Ok,
    });
    NumberField::new("Opacity", value).id_salt("opacity").range(0.0..=100.0).show(ui)
}

/// A number that the binding refuses is no edit. Where a set number or a step that it refuses comes in the pass in which
/// the text is deleted, the field says that its text is empty, so each number has its own value again.
#[trial]
fn a_refused_edit_in_the_pass_of_the_deletion_leaves_the_field_empty() {
    for action in [AccessActionKind::SetValue(90.0), AccessActionKind::Increment] {
        let (mut fixture, pair) = pair_of(NumberLook::default(), first, field_refusing_more);
        select_digits(&mut fixture, 2);
        fixture.type_text("7").settle();
        assert_eq!(pair.borrow().seen(), ([7.0; 2], false), "the typed number goes to both");
        let field = fixture.by_label("Opacity").expect("the field");
        fixture.frame(vec![key_press(Key::Backspace, Modifiers::NONE), access_request_on(action, &field)]);
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{action:?}: each number has its own value again");
    }
}

/// A wheel turn over an empty field shows its number in both until it ends, also a number that the binding refuses. The
/// refusal at its end gives each number its own value back, and the deleted text has ended.
#[trial]
fn a_wheel_turn_that_the_binding_refuses_gives_each_number_its_own_value_back() {
    for typed in ["", "7"] {
        let (mut fixture, pair) = pair_of(NumberLook::default(), first, field_refusing_more);
        select_digits(&mut fixture, 2);
        if !typed.is_empty() {
            fixture.type_text(typed).settle();
        }
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(pair.borrow().seen(), (PAIR, true), "{typed:?}: the empty field");
        fixture.frame(vec![wheel_lines(1.0)]);
        let (stepped, is_empty) = pair.borrow().seen();
        assert!(stepped[0] > START && !is_empty, "{typed:?}: the wheel steps the value: {stepped:?}");
        assert_eq!(stepped[0], stepped[1], "{typed:?}: the wheel's number goes to both");
        fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert_eq!(pair.borrow().seen(), (PAIR, false), "{typed:?}: the turn has ended");
    }
}

/// The notches that Escape left in a canceled wheel turn change nothing, also over text that is deleted after the
/// Escape: the field still says that its text is empty.
#[trial]
fn the_rest_of_a_canceled_wheel_turn_leaves_the_field_empty() {
    let (mut fixture, pair) = pair_field(NumberLook::default(), first);
    fixture.frame(vec![wheel_lines(1.0)]);
    assert_ne!(pair.borrow().numbers, PAIR, "the wheel steps the value");
    fixture.key(Key::Escape, Modifiers::NONE);
    assert_eq!(pair.borrow().seen(), (PAIR, false), "Escape gives each number its own value back");
    fixture.frame(vec![key_press(Key::A, Modifiers::COMMAND), key_press(Key::Backspace, Modifiers::NONE)]);
    assert_eq!(pair.borrow().seen(), (PAIR, true), "the empty field");
    fixture.frame(vec![wheel_lines(1.0)]);
    assert_eq!(pair.borrow().seen(), (PAIR, true), "the next notch of the turn changes nothing");
}

/// The edit of a deleted text ends as a cancel in the pass in which an assistive tool sets a number, before the set
/// number: a host of several numbers gives each its own back and then sets all of them.
#[trial]
fn a_set_number_over_an_empty_field_cancels_the_typing_first() {
    let (mut fixture, value, seen) = focused_field(RootEnv::new(), NumberLook::default());
    select_digits(&mut fixture, 2);
    fixture.type_text("5").settle();
    fixture.key(Key::Backspace, Modifiers::NONE).settle();
    seen.borrow_mut().clear();
    act(&mut fixture, AccessActionKind::SetValue(60.0));
    fixture.settle();
    assert_eq!(value.get(), Some(60.0), "the set number applies");
    assert!(
        matches!(
            seen.borrow().as_slice(),
            [
                EditEvent::Cancel { reason: CancelReason::Unchanged, before: Some(Mixed::Same(Some(before))), .. },
                EditEvent::Set { after: Some(after), .. },
            ] if *before == START && *after == 60.0
        ),
        "a cancel, then the set number: {:?}",
        seen.borrow()
    );
}

/// An Up key over the empty text of a field whose value cannot be blank cancels the typing and then sets the stepped
/// number: one edit, and no commit of the number from before the typing. In the inline look the unit stays in the text,
/// and the unit alone counts as empty.
#[trial]
fn a_key_step_over_an_empty_field_that_cannot_be_blank_is_one_edit() {
    for look in [NumberLook::default(), NumberLook::Inline] {
        let value = Rc::new(Cell::new(START));
        let seen: Rc<RefCell<Vec<EditEvent<f64>>>> = Rc::default();
        let (held, events) = (value.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let field = NumberField::named("Opacity", Bind::bound(&mut now)).id_salt("opacity").range(0.0..=100.0).unit("pt");
            let out = field.popup_slider(0.0..=100.0).step_from_typed().show(ui);
            events.borrow_mut().extend(out.edit.events.iter().cloned());
            held.set(now);
        });
        fixture.root_value(look);
        fixture.settle();
        focus(&mut fixture);
        select_digits(&mut fixture, 2);
        fixture.type_text("7").settle();
        fixture.key(Key::Backspace, Modifiers::NONE).settle();
        assert_eq!(value.get(), START, "{look:?}: the empty field puts the value back");
        seen.borrow_mut().clear();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert!(value.get() > 0.0 && value.get() < START, "{look:?}: the step goes up from blank: {}", value.get());
        assert!(
            matches!(seen.borrow().as_slice(), [EditEvent::Cancel { reason: CancelReason::Unchanged, .. }, EditEvent::Set { .. }]),
            "{look:?}: a cancel, then the stepped number: {:?}",
            seen.borrow()
        );
    }
}

/// An Up key over text that Enter refused cancels the typing and then sets the number one step from the value before
/// it, so the number that was typed before the refused text commits nowhere.
#[trial]
fn a_key_step_over_refused_text_steps_from_the_value_before_the_typing() {
    let value = Rc::new(Cell::new(START));
    let seen: Rc<RefCell<Vec<EditEvent<f64>>>> = Rc::default();
    let (held, events) = (value.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut now = held.get();
        let field = NumberField::named("Opacity", Bind::bound(&mut now)).id_salt("opacity").range(0.0..=100.0);
        let out = field.popup_slider(0.0..=100.0).step_from_typed().show(ui);
        events.borrow_mut().extend(out.edit.events.iter().cloned());
        held.set(now);
    });
    fixture.settle();
    focus(&mut fixture);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    fixture.type_text("x").settle();
    assert_eq!(value.get(), 7.0, "the typed number applies");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(value.get(), START, "Enter refuses the text and puts the value back");
    seen.borrow_mut().clear();
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert!(value.get() > START, "the step goes up from the value before the typing: {}", value.get());
    assert!(
        matches!(
            seen.borrow().as_slice(),
            [
                EditEvent::Cancel { reason: CancelReason::Unchanged, .. },
                EditEvent::Set { before: Mixed::Same(before), .. },
            ] if *before == START
        ),
        "a cancel, then the stepped number: {:?}",
        seen.borrow()
    );
}

/// An Up key whose number the binding refuses changes nothing in a field that steps from typed text, over deleted text
/// and over text that is no number. The text stays open, and Escape puts back the number from before the typing.
#[trial]
fn a_key_step_that_the_binding_refuses_leaves_the_text_open() {
    for (typed, over, held) in [("20", "", START), ("60", "abc", 60.0)] {
        let (value, is_empty) = (Rc::new(Cell::new(START)), Rc::new(Cell::new(false)));
        let seen: Rc<RefCell<Vec<EditEvent<f64>>>> = Rc::default();
        let (shown, empty, events) = (value.clone(), is_empty.clone(), seen.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = shown.get();
            let bound = Bind::bound(&mut now)
                .check(|number| if (10.0..=60.0).contains(number) { Validity::Ok } else { Validity::Refuse(Message::new("Out of reach")) });
            let field = NumberField::named("Opacity", bound).id_salt("opacity").range(0.0..=100.0);
            let out = field.popup_slider(0.0..=100.0).step_from_typed().show(ui);
            empty.set(out.empty_draft);
            events.borrow_mut().extend(out.edit.events.iter().cloned());
            shown.set(now);
        });
        fixture.settle();
        focus(&mut fixture);
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        if over.is_empty() {
            fixture.key(Key::Backspace, Modifiers::NONE).settle();
        } else {
            fixture.type_text(over).settle();
        }
        let open = (held, over.is_empty());
        assert_eq!((value.get(), is_empty.get()), open, "{over:?} after {typed}: the open text");
        seen.borrow_mut().clear();
        fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
        assert_eq!((value.get(), is_empty.get()), open, "{over:?} after {typed}: the refused step leaves it");
        assert!(seen.borrow().is_empty(), "{over:?} after {typed}: and reports no edit: {:?}", seen.borrow());
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!((value.get(), is_empty.get()), (START, false), "{over:?} after {typed}: Escape");
    }
}
