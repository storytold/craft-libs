//! `LineBreaks::Host`: a single-line field that edits one line of its host's document reports the keys and pastes that
//! break or join lines instead of applying them.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::{LineBreak, LineBreaks};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::emath::TSTransform;
use egui::{Event, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The field under test and what its passes reported.
struct Line {
    fixture: Fixture,
    text: Rc<RefCell<String>>,
    breaks: Rc<RefCell<Vec<LineBreak>>>,
    rerun: Rc<Cell<bool>>,
}

impl Line {
    /// A focused `LineBreaks::Host` field over `text`.
    fn new(text: &str) -> Line {
        let text = Rc::new(RefCell::new(text.to_owned()));
        let breaks = Rc::new(RefCell::new(Vec::new()));
        let rerun = Rc::new(Cell::new(false));
        let (shown, reported, discard) = (text.clone(), breaks.clone(), rerun.clone());
        let mut fixture = Fixture::new(move |ui| {
            if discard.take() {
                ui.ctx().request_discard("the trial reruns the pass of the key");
            }
            let out = TextField::new("Line", Bind::bound(&mut *shown.borrow_mut())).line_breaks(LineBreaks::Host).show(ui);
            if let Some(line_break) = out.line_break {
                reported.borrow_mut().push(line_break);
            }
        });
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.idle(2);
        Line { fixture, text, breaks, rerun }
    }

    /// Presses `key` with the pass of the press run twice in its frame; gives what the passes reported.
    fn press(&mut self, key: Key, modifiers: Modifiers) -> Vec<LineBreak> {
        self.breaks.borrow_mut().clear();
        self.rerun.set(true);
        self.fixture.key(key, modifiers);
        self.fixture.idle(2);
        self.breaks.borrow().clone()
    }

    /// Pastes `text`, the pass of the paste run twice in its frame; gives what the passes reported.
    fn paste(&mut self, text: &str) -> Vec<LineBreak> {
        self.breaks.borrow_mut().clear();
        self.rerun.set(true);
        self.fixture.frame(vec![Event::Paste(text.to_owned())]);
        self.fixture.idle(2);
        self.breaks.borrow().clone()
    }

    fn text(&self) -> String {
        self.text.borrow().clone()
    }
}

/// Under `LineBreaks::Host` Enter reports a split at the caret, Backspace at the start with nothing selected reports a
/// join, and a paste with a line break reports the paste over the selection; none of them edits the text or takes
/// the focus away, and each is reported once though its pass runs twice. A paste without a line break and Backspace
/// past the start edit the text as in any field.
#[trial]
fn a_host_line_field_reports_enter_backspace_at_start_and_multiline_paste_without_applying_them() {
    let mut line = Line::new("Hello");
    let before = line.text();

    line.press(Key::Home, Modifiers::NONE);
    let join = line.press(Key::Backspace, Modifiers::NONE);
    assert_eq!(join, vec![LineBreak::JoinPrevious], "Backspace at the start is reported once as a join");
    assert_eq!(line.text(), before, "the join is left to the host");

    line.press(Key::End, Modifiers::NONE);
    line.press(Key::ArrowLeft, Modifiers::NONE);
    line.press(Key::ArrowLeft, Modifiers::NONE);
    let split = line.press(Key::Enter, Modifiers::NONE);
    let at = before.len() - "lo".len();
    assert!(
        matches!(split.as_slice(), [LineBreak::Split { at: reported, .. }] if *reported == at),
        "Enter is reported once as a split at the caret's byte: {split:?}"
    );
    assert_eq!(line.text(), before, "the split is left to the host");
    assert!(line.fixture.focused_stop().is_some(), "the field keeps the focus after Enter");

    line.press(Key::End, Modifiers::NONE);
    line.press(Key::Home, Modifiers::SHIFT);
    let pasted = line.paste("one\ntwo");
    assert!(
        matches!(pasted.as_slice(), [LineBreak::Paste { text, selection, .. }] if text == "one\ntwo" && *selection == (0..before.len())),
        "a paste with a line break is reported once with the selection it replaces: {pasted:?}"
    );
    assert_eq!(line.text(), before, "the pasted lines are left to the host");

    line.press(Key::End, Modifiers::NONE);
    let plain = line.paste("!");
    assert!(plain.is_empty(), "a paste without a line break is no line break");
    assert_eq!(line.text(), format!("{before}!"), "a paste without a line break is inserted at the caret");

    let erased = line.press(Key::Backspace, Modifiers::NONE);
    assert!(erased.is_empty(), "Backspace past the start is no line break");
    assert_eq!(line.text(), before, "Backspace past the start deletes the character before the caret");
}

/// What a field with `breaks` over the selected text "Old" holds after `event`, Enter and a click into another field, which
/// ends a composition that Enter leaves open.
fn entered(breaks: LineBreaks, event: impl FnOnce(egui::Id) -> Event) -> String {
    entered_at(breaks, |id, _| vec![event(id)])
}

/// `entered`, with the events given the middle of the field as well.
fn entered_at(breaks: LineBreaks, events: impl FnOnce(egui::Id, egui::Pos2) -> Vec<Event>) -> String {
    entered_on(TSTransform::IDENTITY, breaks, events)
}

/// `entered_at`, with the fields on a layer that `transform` maps to the screen, and the middle given as it shows there.
fn entered_on(transform: TSTransform, breaks: LineBreaks, events: impl FnOnce(egui::Id, egui::Pos2) -> Vec<Event>) -> String {
    let text = Rc::new(RefCell::new("Old".to_owned()));
    let id = Rc::new(Cell::new(egui::Id::NULL));
    let (shown, field) = (text.clone(), id.clone());
    let mut other = String::new();
    let mut fixture = Fixture::new(move |ui| {
        ui.ctx().set_transform_layer(ui.layer_id(), transform);
        let out = TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).select_on_focus().line_breaks(breaks).show(ui);
        field.set(out.response.id);
        TextField::new("Other", Bind::bound(&mut other)).show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let middle = fixture.by_label("Name").expect("the name field").center();
    fixture.frame(events(id.get(), transform * middle)).settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let other = fixture.by_label("Other").expect("the other field");
    fixture.click(&other).settle();
    text.take()
}

/// An event that brings `text` to the field `id`.
type Entry = fn(egui::Id, &str) -> Event;

fn access(id: egui::Id, action: egui::accesskit::Action, text: &str) -> Event {
    Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
        action,
        target_tree: egui::accesskit::TreeId::ROOT,
        target_node: id.accesskit_id(),
        data: Some(egui::accesskit::ActionData::Value(text.into())),
    })
}

/// Under `LineBreaks::FirstLine` every way text comes in keeps the first line alone, with its tabs. Text that starts with
/// a break has spaces for its breaks.
#[trial]
fn a_first_line_field_takes_the_first_line_however_text_comes_in() {
    use egui::accesskit::Action;
    let ways: [(&str, Entry); 5] = [
        ("typed", |_, text| Event::Text(text.to_owned())),
        ("pasted", |_, text| Event::Paste(text.to_owned())),
        ("composed", |_, text| Event::Ime(egui::ImeEvent::Commit(text.to_owned()))),
        ("set by assistive technology", |id, text| access(id, Action::SetValue, text)),
        ("inserted by assistive technology", |id, text| access(id, Action::ReplaceSelectedText, text)),
    ];
    for (way, event) in ways {
        for (text, kept) in [
            ("one\ntwo\nthree", "one"),
            ("one\r\ntwo", "one"),
            ("one\u{2028}two", "one"),
            ("one\u{b}two", "one"),
            ("one\u{c}two", "one"),
            ("one\u{85}two", "one"),
            ("\u{2029}two", " two"),
            ("a\tb\nc", "a\tb"),
            ("\ntwo\nthree", " two three"),
        ] {
            assert_eq!(entered(LineBreaks::FirstLine, |id| event(id, text)), kept, "{text:?} {way}");
        }
    }
    let composing = |text: &str| Event::Ime(egui::ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None });
    let (cut, plain) = (entered(LineBreaks::FirstLine, |_| composing("one\ntwo")), entered(LineBreaks::Field, |_| composing("one")));
    assert_ne!(plain, "Old", "text still composed when the field ends enters");
    assert_eq!(cut, plain, "text still composed when the field ends");
    let pasted = entered(LineBreaks::Field, |_| Event::Paste("one\ntwo".to_owned()));
    assert_eq!(pasted, "one two", "without the option a paste keeps every line");
    // A middle click pastes the primary selection into egui's own widget, past the adapter's paste, with the pointer over
    // the field. Each text is compared with the same click of the text the field keeps.
    let primary = |text: &str| {
        let text = text.to_owned();
        move |_: egui::Id, pos: egui::Pos2| vec![Event::PointerMoved(pos), Event::MiddleClickPaste { pos, text }]
    };
    let plain = entered_at(LineBreaks::Field, primary("one"));
    assert_ne!(plain, "Old", "a middle click enters its text");
    for text in ["one\ntwo\nthree", "one\r\ntwo"] {
        assert_eq!(entered_at(LineBreaks::FirstLine, primary(text)), plain, "{text:?} pasted by a middle click");
    }
    assert_eq!(entered_at(LineBreaks::FirstLine, primary("\ntwo\nthree")), entered_at(LineBreaks::Field, primary(" two three")), "a leading break");
    assert_eq!(
        entered_at(LineBreaks::Field, primary("one\ntwo")),
        entered_at(LineBreaks::Field, primary("one two")),
        "without the option a middle click keeps every line"
    );
    // The click's position is on screen, which a transformed layer maps away from the field's own.
    let moved = TSTransform::from_translation(egui::vec2(0.0, 200.0));
    let plain = entered_on(moved, LineBreaks::Field, primary("one"));
    assert_ne!(plain, "Old", "a middle click enters its text on a transformed layer");
    assert_eq!(entered_on(moved, LineBreaks::FirstLine, primary("one\ntwo")), plain, "a middle click on a transformed layer");
}
