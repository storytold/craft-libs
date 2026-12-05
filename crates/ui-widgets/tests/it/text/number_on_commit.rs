//! A number field that applies on commit (`NumberField::applies_on_commit`), as an options bar's font size or stroke
//! width: typing and the step keys change only its text until Enter, Tab or a click elsewhere commits it, and Escape
//! puts the text back.

use craft_behavior::EditEvent;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::click;
use craft_ui::testing::{Frames, trial};
use craft_ui::text::NumberField;
use egui::{Event, Key, Modifiers, Rect, Ui};
use std::cell::{Cell, RefCell};

const START: f64 = 50.0;

/// What the field reported over a run of frames.
#[derive(Default)]
struct Seen {
    /// Proposals of a running gesture: values the host would apply before the commit.
    updates: usize,
    /// Commits and one-step sets: one history step each.
    commits: usize,
}

/// A bound number field of a fixed id, driven frame by frame.
struct Rig {
    frames: Frames,
    value: RefCell<Option<f64>>,
    rect: Cell<Rect>,
    seen: RefCell<Seen>,
}

impl Rig {
    fn new() -> Rig {
        let mut rig = Rig { frames: Frames::new(), value: RefCell::new(Some(START)), rect: Cell::new(Rect::NOTHING), seen: RefCell::default() };
        rig.idle(3);
        rig
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, value, rect, seen } = self;
        frames.frame(events, |ui| show(ui, value, rect, seen));
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn focus(&mut self) {
        let Rig { frames, value, rect, seen } = self;
        let at = rect.get().center();
        click(frames, at, &mut |ui| show(ui, value, rect, seen));
        self.idle(2);
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![key_press(key, Modifiers::NONE)]);
        self.idle(3);
    }

    /// Selects the text and types `text` over it.
    fn type_over(&mut self, text: &str) {
        self.frame(vec![key_press(Key::A, Modifiers::COMMAND)]);
        self.idle(1);
        self.frame(vec![Event::Text(text.into())]);
        self.idle(3);
    }

    fn value(&self) -> Option<f64> {
        *self.value.borrow()
    }

    /// Whether the field shows `text` in the latest frame.
    fn shows(&self, text: &str) -> bool {
        self.frames.texts().iter().any(|painted| painted.text == text)
    }
}

fn show(ui: &mut Ui, value: &RefCell<Option<f64>>, rect: &Cell<Rect>, seen: &RefCell<Seen>) {
    let mut guard = value.borrow_mut();
    let out = NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(1.0..=1000.0).applies_on_commit().show(ui);
    rect.set(out.response.rect);
    let mut seen = seen.borrow_mut();
    for event in out.edit.events {
        match event {
            EditEvent::Update { .. } => seen.updates += 1,
            EditEvent::Commit { .. } | EditEvent::Set { .. } => seen.commits += 1,
            _ => {}
        }
    }
    // The next Tab stop, for Tab to leave the field.
    let _ = NumberField::new("Other", Bind::given(Some(1.0))).id_salt("other").show(ui);
}

/// A typed number shows in the field and changes the value only on Enter, in one step.
#[trial]
fn a_typed_number_applies_on_enter_only() {
    let mut rig = Rig::new();
    rig.focus();
    rig.type_over("30");
    assert_eq!(rig.value(), Some(START), "typing alone leaves the value");
    assert!(rig.shows("30"), "the field shows the typed text");
    rig.key(Key::Enter);
    let committed = rig.value().unwrap_or(START);
    assert_ne!(committed, START, "Enter changes the value");
    assert!(rig.shows(&format!("{committed}")), "the field shows the committed value");
    let seen = rig.seen.borrow();
    assert_eq!(seen.updates, 0, "nothing was proposed before the commit");
    assert_eq!(seen.commits, 1, "the commit is one step");
}

/// Up steps the text, not the value; Enter commits the stepped value in one step.
#[trial]
fn up_steps_the_text_and_enter_applies_it() {
    let mut rig = Rig::new();
    rig.focus();
    for _ in 0..3 {
        rig.key(Key::ArrowUp);
    }
    assert_eq!(rig.value(), Some(START), "the steps leave the value");
    assert!(!rig.shows(&format!("{START}")), "the field no longer shows the old value");
    rig.key(Key::Enter);
    assert!(rig.value().unwrap_or(START) > START, "Enter applies the stepped value");
    let seen = rig.seen.borrow();
    assert_eq!(seen.updates, 0, "nothing was proposed before the commit");
    assert_eq!(seen.commits, 1, "three steps and Enter are one step");
}

/// A step after typing starts from the typed text, still without applying it.
#[trial]
fn a_step_after_typing_starts_from_the_typed_text() {
    let mut rig = Rig::new();
    rig.focus();
    rig.type_over("30");
    rig.key(Key::ArrowUp);
    assert_eq!(rig.value(), Some(START), "typing and a step leave the value");
    rig.key(Key::Enter);
    let committed = rig.value().unwrap_or(START);
    assert!(committed > 30.0 && committed < START, "the step went on from the typed 30, not from the value");
    assert_eq!(rig.seen.borrow().commits, 1, "the commit is one step");
}

/// Escape after typing and steps puts the field's text back and leaves the value.
#[trial]
fn escape_puts_the_text_back() {
    let mut rig = Rig::new();
    rig.focus();
    rig.type_over("30");
    rig.key(Key::ArrowDown);
    rig.key(Key::Escape);
    assert_eq!(rig.value(), Some(START), "Escape leaves the value");
    assert!(rig.shows(&format!("{START}")), "the field shows the value again");
    rig.key(Key::Enter);
    assert_eq!(rig.value(), Some(START), "an Enter after Escape commits nothing new");
    assert_eq!(rig.seen.borrow().commits, 0, "no step was made");
}

/// Tab commits the stepped text as leaving the field does.
#[trial]
fn tab_applies_the_stepped_text() {
    let mut rig = Rig::new();
    rig.focus();
    rig.key(Key::ArrowDown);
    assert_eq!(rig.value(), Some(START), "the step leaves the value");
    rig.key(Key::Tab);
    assert!(rig.value().unwrap_or(START) < START, "Tab applies the stepped value");
    assert_eq!(rig.seen.borrow().commits, 1, "the commit is one step");
}
