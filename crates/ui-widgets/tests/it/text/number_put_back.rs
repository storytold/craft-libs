//! What puts a live number field's value back: Escape during a wheel run, and emptying the typed text.

use craft_behavior::{CancelReason, EditEvent, GESTURE_GAP, Mixed};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, NumberLook};
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, Vec2};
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

/// The notches left in a wheel gesture whose run Escape canceled do not apply a sum typed after the Escape; a notch of
/// the next gesture applies it and steps from it.
#[trial]
fn a_canceled_wheel_gesture_leaves_a_typed_sum_open() {
    let (mut fixture, value, _) = focused_field(RootEnv::new(), NumberLook::default());
    fixture.frame(vec![wheel_lines(1.0)]);
    assert!(value.get() > Some(START), "the notch moved the value: {:?}", value.get());
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.frame(vec![Event::Text("30+10".into())]);
    assert_eq!(value.get(), Some(START), "the sum waits in the draft");

    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), Some(START), "the rest of the canceled gesture leaves the sum open");
    fixture.frame(vec![wheel_lines(1.0)]);
    fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(value.get(), Some(41.0), "the next gesture steps from the sum");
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
