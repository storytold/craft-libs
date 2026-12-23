//! `TextOptions::submit_key`: which Enter chord submits a multi-line field and which one breaks the line.

use craft_keymap::Mods;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::SubmitKey;
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Event, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Types "Hi" into a three-line field that submits on `submit_key`, then presses Enter with `modifiers`, rerunning
/// the pass of the press inside its frame. Gives the bound text and how many passes reported `submitted`.
fn press_enter(submit_key: SubmitKey, modifiers: Modifiers) -> (String, u32) {
    let text = Rc::new(RefCell::new(String::new()));
    let submits = Rc::new(Cell::new(0u32));
    let rerun = Rc::new(Cell::new(false));
    let (shown, counted, discard) = (text.clone(), submits.clone(), rerun.clone());
    let mut fixture = Fixture::new(move |ui| {
        if discard.take() {
            ui.ctx().request_discard("the trial reruns the pass of the Enter");
        }
        let out = TextField::new("Reply", Bind::bound(&mut *shown.borrow_mut())).lines(3).submits().submit_key(submit_key).show(ui);
        counted.set(counted.get() + u32::from(out.submitted));
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.type_text("Hi");
    fixture.idle(2);
    assert_eq!(*text.borrow(), "Hi", "the field takes the typing");
    submits.set(0);
    rerun.set(true);
    fixture.key(Key::Enter, modifiers);
    fixture.idle(2);
    let typed = text.borrow().clone();
    (typed, submits.get())
}

/// Under `SubmitKey::Enter` plain, Cmd and Ctrl+Enter submit and leave the text as it was, and Shift+Enter breaks the
/// line once without submitting; under the default `CommandEnter` plain Enter breaks the line and Cmd+Enter submits.
/// The pass of each Enter runs twice in its frame: the second applies none of the first's input, so nothing submits
/// or breaks twice.
#[trial]
fn enter_submits_and_shift_enter_breaks_a_line_under_the_enter_key() {
    for (chord, modifiers) in [("Enter", Modifiers::NONE), ("Cmd+Enter", Modifiers::COMMAND), ("Ctrl+Enter", Modifiers::CTRL)] {
        let (text, submits) = press_enter(SubmitKey::Enter, modifiers);
        assert_eq!(submits, 1, "{chord} submits once under the Enter key");
        assert_eq!(text, "Hi", "{chord} under the Enter key leaves the text unchanged");
    }
    let (text, submits) = press_enter(SubmitKey::Enter, Modifiers::SHIFT);
    assert_eq!(submits, 0, "Shift+Enter does not submit under the Enter key");
    assert_eq!(text, "Hi\n", "Shift+Enter breaks the line once under the Enter key");

    let (text, submits) = press_enter(SubmitKey::CommandEnter, Modifiers::NONE);
    assert_eq!(submits, 0, "plain Enter does not submit under the default key");
    assert_eq!(text, "Hi\n", "plain Enter breaks the line once under the default key");
    let (text, submits) = press_enter(SubmitKey::default(), Modifiers::COMMAND);
    assert_eq!(submits, 1, "Cmd+Enter submits once under the default key");
    assert_eq!(text, "Hi", "Cmd+Enter under the default key leaves the text unchanged");
}

/// Types "Hi" into a field of `lines` lines that submits on `submit_key`, then gives it `events` in one frame. Gives the
/// bound text and the modifiers of each submit.
fn give_frame(lines: usize, submit_key: SubmitKey, events: Vec<Event>) -> (String, Vec<Mods>) {
    let text = Rc::new(RefCell::new(String::new()));
    let submits = Rc::new(RefCell::new(Vec::new()));
    let (shown, seen) = (text.clone(), submits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let out = TextField::new("Reply", Bind::bound(&mut *shown.borrow_mut())).lines(lines).submits().submit_key(submit_key).show(ui);
        seen.borrow_mut().extend(out.submitted.then_some(out.submit_mods));
    });
    fixture.settle().key(Key::Tab, Modifiers::NONE).type_text("Hi").frame(events).settle();
    (text.take(), submits.take())
}

/// An Enter goes by the modifiers it was pressed with, whatever changes after it in its frame: a slow frame holds a
/// whole chord, so the modifier is up again when the field reads the Enter, and one pressed next is already down. They
/// decide whether the Enter submits or breaks the line, and they are the submit's `submit_mods`.
#[trial]
fn an_enter_goes_by_the_modifiers_it_was_pressed_with() {
    let chord = |held: Modifiers| vec![Event::ModifiersChanged(held), key_press(Key::Enter, held), Event::ModifiersChanged(Modifiers::NONE)];
    let plain_before = |next: Modifiers| vec![key_press(Key::Enter, Modifiers::NONE), Event::ModifiersChanged(next)];
    let submits = |mods: Mods| ("Hi".to_owned(), vec![mods]);
    let breaks_the_line = ("Hi\n".to_owned(), Vec::new());

    let line = |events| give_frame(1, SubmitKey::default(), events);
    assert_eq!(line(chord(Modifiers::SHIFT)), submits(Mods::SHIFT), "Shift+Enter in a single line keeps its Shift");
    assert_eq!(line(plain_before(Modifiers::SHIFT)), submits(Mods::NONE), "Enter in a single line takes no later Shift");

    let note = |events| give_frame(3, SubmitKey::CommandEnter, events);
    assert_eq!(note(chord(Modifiers::COMMAND)), submits(Mods::CMD), "Cmd+Enter submits");
    assert_eq!(note(plain_before(Modifiers::COMMAND)), breaks_the_line, "Enter before a Cmd chord only breaks the line");

    let chat = |events| give_frame(3, SubmitKey::Enter, events);
    assert_eq!(chat(chord(Modifiers::SHIFT)), breaks_the_line, "Shift+Enter only breaks the line under the Enter key");
    assert_eq!(chat(plain_before(Modifiers::SHIFT)), submits(Mods::NONE), "Enter before a capital submits under the Enter key");
}

/// Two Enters in one frame give one submit, that of the last one that submits: a Cmd+Enter is not lost to a plain Enter
/// after it, which breaks the line.
#[trial]
fn of_two_enters_in_a_frame_the_last_that_submits_counts() {
    let two = |first: Modifiers| vec![key_press(Key::Enter, first), key_press(Key::Enter, Modifiers::NONE)];
    let (_, submits) = give_frame(1, SubmitKey::default(), two(Modifiers::SHIFT));
    assert_eq!(submits, [Mods::NONE], "a single line submits once, with the last Enter's modifiers");
    let (_, submits) = give_frame(3, SubmitKey::CommandEnter, two(Modifiers::COMMAND));
    assert_eq!(submits, [Mods::CMD], "Cmd+Enter submits with a plain Enter after it");
    // Under the Enter key a Shift+Enter breaks the line and the plain Enter submits, whichever comes first. A
    // Shift+Enter that comes second leaves Shift down at the end of the frame.
    for (first, last) in [(Modifiers::SHIFT, Modifiers::NONE), (Modifiers::NONE, Modifiers::SHIFT)] {
        let events = vec![key_press(Key::Enter, first), Event::ModifiersChanged(last), key_press(Key::Enter, last)];
        assert_eq!(give_frame(3, SubmitKey::Enter, events), ("Hi\n".to_owned(), vec![Mods::NONE]), "an Enter with {first:?}, then one with {last:?}");
    }
}
