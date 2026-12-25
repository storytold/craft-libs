//! `LineBreaks::Host`: a single-line field that edits one line of its host's document reports the keys and pastes that
//! break or join lines instead of applying them.

use craft_ui::contract::{Bind, Show as _};
use craft_ui::primitives::{LineBreak, LineBreaks};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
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
