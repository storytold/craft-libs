//! `TextOptions::submit_key`: which Enter chord submits a multi-line field and which one breaks the line. And
//! `TextField::enter_ends_edit`: which Enter reaches the scope's default action.

use craft_theme::Rgba;
use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::SubmitKey;
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{HexCodec, TextField};
use egui::{Key, Modifiers};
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

/// A field that submits, and one of several lines, take every Enter: when a slow frame gets two from a held key, the
/// scope's default action takes neither.
#[trial]
fn two_enters_in_one_frame_are_both_the_fields() {
    for (lines, typed) in [(1, "Hi"), (3, "Hi\n\n")] {
        let text = Rc::new(RefCell::new(String::new()));
        let defaults = Rc::new(Cell::new(0u32));
        let (shown, seen) = (text.clone(), defaults.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shown.borrow_mut();
            let field = TextField::new("Reply", Bind::bound(&mut *value));
            if lines == 1 { field.submits() } else { field.lines(lines) }.show(ui);
            seen.set(seen.get() + u32::from(craft_ui::testing::focus::take_submit(ui.ctx())));
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).type_text("Hi");
        fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE), key_repeat(Key::Enter, Modifiers::NONE)]);
        fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]).settle();
        assert_eq!(*text.borrow(), typed, "lines: {lines}");
        assert_eq!(defaults.get(), 0, "lines: {lines}");
    }
}

/// With `enter_ends_edit`, an Enter on a typed value is the field's whether the codec takes the text or refuses it, and
/// an Enter with no edit under way reaches the scope's default action; without it every Enter does.
#[trial]
fn with_enter_ends_edit_a_refused_enter_stays_in_the_field_too() {
    let enter = |ends_edit: bool, typed: &str| {
        let value = Rc::new(Cell::new(Rgba::rgb(0, 0, 0)));
        let defaults = Rc::new(Cell::new(0u32));
        let (held, seen) = (value.clone(), defaults.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut color = held.get();
            let field = TextField::with_codec("Color", Bind::bound(&mut color), HexCodec::default());
            if ends_edit { field.enter_ends_edit() } else { field }.show(ui);
            held.set(color);
            if craft_ui::testing::focus::take_submit(ui.ctx()) {
                seen.set(seen.get() + 1);
            }
        });
        fixture.settle();
        let field = fixture.by_label("Color").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND);
        if !typed.is_empty() {
            fixture.type_text(typed);
        }
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        defaults.get()
    };
    assert_eq!(enter(true, "ff8000"), 0, "the Enter that commits is the field's");
    assert_eq!(enter(true, "12"), 0, "the Enter on text the codec refuses is the field's");
    assert!(enter(true, "") > 0, "an Enter with no edit under way reaches the default action");
    assert!(enter(false, "12") > 0, "without it a refused Enter goes on as before");
}
