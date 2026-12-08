//! A number field that applies on commit (`NumberField::applies_on_commit`), as an options bar's font size or stroke
//! width: typing and the step keys change only its text until Enter, Tab or a click elsewhere commits it, and Escape
//! puts the text back.

use craft_behavior::EditEvent;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{click, moved, wheel_lines};
use craft_ui::testing::{Frames, trial};
use craft_ui::text::NumberField;
use egui::{Event, Id, Key, Modifiers, Rect, Ui};
use std::cell::{Cell, RefCell};

const START: f64 = 50.0;

/// What the field reported over a run of frames.
#[derive(Default)]
struct Seen {
    /// Proposals of a running gesture: values the host would apply before the commit.
    updates: usize,
    /// Commits and one-step sets: one history step each.
    commits: usize,
    /// Passes that reported a live (as-typed) range alert.
    live: usize,
}

/// What a rig sets on its field beyond the label, the binding, the range and `applies_on_commit`.
type Shape = for<'a> fn(NumberField<'a>) -> NumberField<'a>;

/// The field as it shows, and what it reported.
struct Field {
    value: RefCell<Option<f64>>,
    rect: Cell<Rect>,
    id: Cell<Option<Id>>,
    seen: RefCell<Seen>,
    shape: Shape,
    /// The top of the field's range, which a test may lower while a draft is pending.
    high: Cell<f64>,
}

/// A bound number field of a fixed id, driven frame by frame.
struct Rig {
    frames: Frames,
    field: Field,
}

impl Rig {
    fn new() -> Rig {
        Rig::with(START, |field| field)
    }

    /// A rig whose field starts at `start` and is shaped by `shape`.
    fn with(start: f64, shape: Shape) -> Rig {
        let field = Field {
            value: RefCell::new(Some(start)),
            rect: Cell::new(Rect::NOTHING),
            id: Cell::new(None),
            seen: RefCell::default(),
            shape,
            high: Cell::new(1000.0),
        };
        let mut rig = Rig { frames: Frames::new(), field };
        rig.idle(3);
        rig
    }

    fn frame(&mut self, events: Vec<Event>) {
        let Rig { frames, field } = self;
        frames.frame(events, |ui| show(ui, field));
    }

    fn idle(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(Vec::new());
        }
    }

    fn focus(&mut self) {
        let Rig { frames, field } = self;
        let at = field.rect.get().center();
        click(frames, at, &mut |ui| show(ui, field));
        self.idle(2);
    }

    fn key(&mut self, key: Key) {
        self.key_with(key, Modifiers::NONE);
    }

    fn key_with(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(vec![key_press(key, modifiers)]);
        self.idle(3);
    }

    /// One wheel notch up over the field.
    fn wheel_up(&mut self) {
        let at = self.field.rect.get().center();
        self.frame(vec![moved(at), wheel_lines(1.0)]);
        self.idle(3);
    }

    /// The numeric value the field's accessible node reports.
    fn numeric(&mut self) -> Option<f64> {
        let id = self.field.id.get()?;
        self.frames.tree().numeric(id).and_then(|numeric| numeric.value)
    }

    /// Selects the text and deletes it.
    fn clear(&mut self) {
        self.frame(vec![key_press(Key::A, Modifiers::COMMAND)]);
        self.idle(1);
        self.key(Key::Backspace);
    }

    /// Selects the text and types `text` over it.
    fn type_over(&mut self, text: &str) {
        self.frame(vec![key_press(Key::A, Modifiers::COMMAND)]);
        self.idle(1);
        self.frame(vec![Event::Text(text.into())]);
        self.idle(3);
    }

    fn value(&self) -> Option<f64> {
        *self.field.value.borrow()
    }

    fn seen(&self) -> std::cell::Ref<'_, Seen> {
        self.field.seen.borrow()
    }

    /// Whether the field shows `text` in the latest frame.
    fn shows(&self, text: &str) -> bool {
        self.frames.texts().iter().any(|painted| painted.text == text)
    }
}

fn show(ui: &mut Ui, field: &Field) {
    let mut guard = field.value.borrow_mut();
    let out =
        (field.shape)(NumberField::new("Size", Bind::bound(&mut *guard)).id_salt("size").range(1.0..=field.high.get()).applies_on_commit()).show(ui);
    field.rect.set(out.response.rect);
    field.id.set(Some(out.response.id));
    let mut seen = field.seen.borrow_mut();
    seen.live += usize::from(out.live_out_of_range.is_some());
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
    let seen = rig.seen();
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
    let seen = rig.seen();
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
    assert_eq!(rig.seen().commits, 1, "the commit is one step");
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
    assert_eq!(rig.seen().commits, 0, "no step was made");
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
    assert_eq!(rig.seen().commits, 1, "the commit is one step");
}

/// A step finer than the decimals the field writes still commits: the draft's short text stands for the stepped number.
#[trial]
fn a_step_finer_than_the_shown_decimals_survives_enter() {
    let mut rig = Rig::with(1.0, |field| field.step(0.001).max_decimals(2));
    rig.focus();
    rig.key(Key::ArrowUp);
    rig.key(Key::ArrowUp);
    assert_eq!(rig.value(), Some(1.0), "the steps leave the value");
    rig.key(Key::Enter);
    assert!(rig.value().unwrap_or(1.0) > 1.0, "Enter applies the fine steps, not the rounded text");
}

/// A fine step on a field that snaps typed numbers to its step is not snapped back when it commits.
#[trial]
fn a_fine_step_is_not_snapped_like_typed_text() {
    let mut rig = Rig::with(5.0, |field| field.step(1.0).snap_typed(true));
    rig.focus();
    rig.key_with(Key::ArrowUp, Modifiers::ALT);
    rig.key(Key::Enter);
    let committed = rig.value().unwrap_or(5.0);
    assert!(committed > 5.0 && committed < 6.0, "Enter applies the fine step");
}

/// The wheel over a pending typed number steps from it, in the text, and the value waits for the commit.
#[trial]
fn the_wheel_steps_from_the_typed_text() {
    let mut rig = Rig::new();
    rig.focus();
    rig.type_over("30");
    rig.wheel_up();
    assert_eq!(rig.value(), Some(START), "the wheel leaves the value while the text is pending");
    rig.key(Key::Enter);
    let committed = rig.value().unwrap_or(START);
    assert!(committed > 30.0 && committed < START, "the wheel went on from the typed 30, not from the value");
}

/// The accessible numeric value follows the pending text, not the applied value.
#[trial]
fn the_numeric_value_follows_the_pending_text() {
    let mut rig = Rig::new();
    rig.focus();
    rig.key(Key::ArrowUp);
    assert_eq!(rig.value(), Some(START), "the step leaves the value");
    assert!(rig.numeric().is_some_and(|numeric| numeric > START), "the node reads the stepped text");
    rig.type_over("30");
    assert!(rig.numeric().is_some_and(|numeric| numeric < START), "the node reads the typed text");
}

/// The wheel over a draft whose text was all deleted steps in the text too: the value waits for the commit.
#[trial]
fn the_wheel_over_an_emptied_draft_leaves_the_value() {
    let mut rig = Rig::new();
    rig.focus();
    rig.clear();
    rig.wheel_up();
    assert_eq!(rig.value(), Some(START), "the wheel leaves the value while the text is pending");
    assert_eq!(rig.seen().updates + rig.seen().commits, 0, "nothing was proposed or applied");
}

/// A stepped draft committed after the range shrank below it commits inside the new range.
#[trial]
fn a_stepped_draft_commits_inside_a_range_that_shrank() {
    let mut rig = Rig::new();
    rig.focus();
    rig.key(Key::ArrowUp);
    rig.field.high.set(START);
    rig.idle(2);
    rig.key(Key::Enter);
    assert!(rig.value().is_some_and(|value| value <= START), "the commit is held to the range the field has now");
}

/// Steps and the wheel past the top of the range under an open draft raise no live range alert, and Enter commits
/// them once, inside the range.
#[trial]
fn steps_past_the_range_raise_no_live_alert_and_commit_once() {
    let mut rig = Rig::with(999.0, |field| field.step(1.0));
    rig.focus();
    for _ in 0..3 {
        rig.key(Key::ArrowUp);
    }
    rig.wheel_up();
    assert_eq!(rig.value(), Some(999.0), "the steps leave the value");
    rig.key(Key::Enter);
    assert!(rig.value().is_some_and(|value| value > 999.0 && value <= 1000.0), "Enter applies the steps, held to the range");
    let seen = rig.seen();
    assert_eq!(seen.live, 0, "no pass reported a live range alert");
    assert_eq!(seen.commits, 1, "the steps and Enter are one step");
}
