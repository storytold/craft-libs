//! Text composed through an input method replaces the selection in every framework text field, as typed text does. A
//! composition that is cancelled leaves the selected text deleted, as egui's own `TextEdit` does.

use craft_ui::contract::{Bind, MemoProps, MemoView, Props as _, Show as _, Tracked, bind_tracked};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, MemoRun, last_frame_memo_runs, pointer, trial};
use craft_ui::text::{NumberField, TextField};
use egui::accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TextPosition, TextSelection, TreeId};
use egui::{Event, ImeEvent, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const START: &str = "1234";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Line,
    Lines,
    Masked,
    Number,
    NumericOnly,
}

/// What is selected, and the text on either side of it.
#[derive(Clone, Copy, Debug)]
enum Selected {
    /// Nothing, the caret after "1".
    Nothing,
    /// "23", the caret after it.
    Forward,
    /// "23", the caret before it.
    Backward,
    All,
}

/// Every kind of field and every selection. A trial that also goes through a table of its own pairs each row with one of
/// these ([`field_of_row`]), and has at least as many rows: every pair with every row takes a minute.
const FIELDS: [(Kind, Selected); 5] = [
    (Kind::Number, Selected::All),
    (Kind::Line, Selected::Forward),
    (Kind::Lines, Selected::Backward),
    (Kind::Masked, Selected::Nothing),
    (Kind::NumericOnly, Selected::Backward),
];

fn field_of_row(row: usize) -> (Kind, Selected) {
    FIELDS[row % FIELDS.len()]
}

impl Selected {
    /// The text once `insert` is in the selection's place.
    fn with(self, insert: &str) -> String {
        match self {
            Selected::Nothing => format!("1{insert}234"),
            Selected::Forward | Selected::Backward => format!("1{insert}4"),
            Selected::All => insert.to_owned(),
        }
    }
}

struct Typing {
    fixture: Fixture,
    kind: Kind,
    /// The app's value; a number as its text.
    value: Rc<RefCell<String>>,
    read_only: Rc<Cell<bool>>,
    /// Text the app puts in the selection's place in the next pass (`TextField::replace_selection`).
    insert: Rc<Cell<Option<&'static str>>>,
}

impl Typing {
    /// The field over "1234" with the focus and `selected` selected.
    fn new(kind: Kind, selected: Selected) -> Self {
        let value = Rc::new(RefCell::new(START.to_owned()));
        let read_only = Rc::new(Cell::new(false));
        let (held, locked) = (value.clone(), read_only.clone());
        let insert = Rc::new(Cell::new(None));
        let inserted = insert.clone();
        let mut other = String::new();
        let mut fixture = Fixture::new(move |ui| {
            TextField::new("Other", Bind::bound(&mut other)).show(ui);
            let mut text = held.borrow_mut();
            if matches!(kind, Kind::Number | Kind::NumericOnly) {
                let mut number = text.parse::<f64>().ok();
                NumberField::new("Field", Bind::bound(&mut number)).numeric_only(kind == Kind::NumericOnly).read_only(locked.get()).show(ui);
                *text = number.map_or_else(String::new, |number| number.to_string());
            } else {
                let field = TextField::new("Field", Bind::bound(&mut *text));
                let field = match inserted.take() {
                    Some(insert) => field.replace_selection(insert),
                    None => field,
                };
                match kind {
                    Kind::Lines => field.lines(3),
                    Kind::Masked => field.masked(),
                    _ => field,
                }
                .read_only(locked.get())
                .show(ui);
            }
        });
        fixture.settle();
        let field = fixture.by_label("Field").expect("the field");
        fixture.click(&field);
        let (plain, shift) = (Modifiers::NONE, Modifiers::SHIFT);
        let keys: &[(Key, Modifiers)] = match selected {
            Selected::Nothing => &[(Key::Home, plain), (Key::ArrowRight, plain)],
            Selected::Forward => &[(Key::Home, plain), (Key::ArrowRight, plain), (Key::ArrowRight, shift), (Key::ArrowRight, shift)],
            Selected::Backward => &[(Key::End, plain), (Key::ArrowLeft, plain), (Key::ArrowLeft, shift), (Key::ArrowLeft, shift)],
            Selected::All => &[(Key::A, Modifiers::COMMAND)],
        };
        fixture.frame(keys.iter().map(|(key, modifiers)| key_press(*key, *modifiers)).collect()).settle();
        Typing { fixture, kind, value, read_only, insert }
    }

    /// Sends each frame's events, a pause between the frames.
    fn send(&mut self, frames: &[&[ImeEvent]]) {
        for events in frames {
            self.fixture.frame(events.iter().cloned().map(Event::Ime).collect()).settle();
        }
    }

    /// The text the field shows; a masked field's is the app's value, which its accessible text does not tell.
    fn text(&self) -> String {
        if self.kind == Kind::Masked {
            return self.value();
        }
        let field = self.fixture.by_label("Field").expect("the field");
        self.fixture.tree().value_of(field.node).unwrap_or_default().to_owned()
    }

    fn value(&self) -> String {
        self.value.borrow().clone()
    }

    /// An AccessKit request for the field.
    fn request(&self, action: Action, data: ActionData) -> Event {
        let field = self.fixture.by_label("Field").expect("the field");
        let target_node = NodeId(field.node.raw());
        Event::AccessKitActionRequest(ActionRequest { action, target_tree: TreeId::ROOT, target_node, data: Some(data) })
    }

    /// An AccessKit request for a caret at the start of the field.
    fn request_caret_at_start(&self) -> Event {
        self.request_selection(0, 0)
    }

    /// An AccessKit request for a selection of the characters from `anchor` to `focus` of the text the field shows.
    fn request_selection(&self, anchor: usize, focus: usize) -> Event {
        let field = self.fixture.by_label("Field").expect("the field");
        let tree = self.fixture.tree();
        let nodes = &tree.update().nodes;
        let node = |id: NodeId| nodes.iter().find(|(at, _)| *at == id).map(|(_, node)| node);
        let children = node(NodeId(field.node.raw())).expect("the field's node").children();
        let run = children.iter().copied().find(|id| node(*id).is_some_and(|node| node.role() == Role::TextRun)).expect("a text run");
        let position = |character_index| TextPosition { node: run, character_index };
        let selection = TextSelection { anchor: position(anchor), focus: position(focus) };
        self.request(Action::SetTextSelection, ActionData::SetTextSelection(selection))
    }
}

fn preedit(text: &str) -> ImeEvent {
    ImeEvent::Preedit { text: text.to_owned(), active_range_chars: None }
}

fn commit(text: &str) -> ImeEvent {
    ImeEvent::Commit(text.to_owned())
}

/// Sends each row's frames of events to one of the fields and checks what takes the selection's place: `None` where the
/// selection stays.
fn check_sequences(sequences: &[(&[&[ImeEvent]], Option<&str>)]) {
    for (row, (frames, insert)) in sequences.iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let case = format!("{kind:?}, {selected:?}, {frames:?}");
        let mut typing = Typing::new(kind, selected);
        typing.send(frames);
        let text = insert.map_or_else(|| START.to_owned(), |insert| selected.with(insert));
        assert_eq!(typing.text(), text, "{case}");
        // The caret is after the composed text, or the selection still stands.
        typing.fixture.type_text("9").settle();
        assert_eq!(typing.text(), selected.with(&format!("{}9", insert.unwrap_or_default())), "typing after {case}");
        assert_eq!(typing.value(), typing.text(), "the app's value after {case}");
    }
}

/// Every order in which input methods commit a composition. winit sends an empty preedit before the commit on macOS,
/// Windows, X11 and Wayland; other hosts send the commit alone.
#[trial]
fn composed_text_replaces_the_selection() {
    check_sequences(&[
        (&[&[preedit("7")], &[preedit(""), commit("7")]], Some("7")),
        (&[&[preedit("7")], &[preedit("")], &[commit("7")]], Some("7")),
        (&[&[preedit("7")], &[commit("7")]], Some("7")),
        (&[&[preedit("7"), preedit(""), commit("7")]], Some("7")),
        (&[&[preedit("5")], &[preedit("56")], &[preedit(""), commit("78")]], Some("78")),
        (&[&[commit("7")]], Some("7")),
        // The next composition starts in the frame that commits the one before it.
        (&[&[preedit("7")], &[preedit(""), commit("7"), preedit("8")], &[preedit(""), commit("8")]], Some("78")),
    ]);
}

/// A cancelled composition leaves the selected text deleted; an empty preedit or commit with nothing composed leaves the
/// selection.
#[trial]
fn a_cancelled_composition_deletes_the_selected_text() {
    check_sequences(&[
        (&[&[preedit("7")], &[preedit("")]], Some("")),
        (&[&[preedit("7")], &[commit("")]], Some("")),
        (&[&[preedit("7")], &[preedit("")], &[preedit("8")], &[preedit(""), commit("8")]], Some("8")),
        // Nothing composed.
        (&[&[preedit("")]], None),
        (&[&[commit("")]], None),
        (&[&[preedit(""), commit("")]], None),
    ]);
}

/// Text that is typed beside a composition stays, in the order in which it arrived, also where one frame brings both. Text
/// typed while a composition runs takes the place of its marked text, and the end that the host still sends for it inserts
/// nothing more.
#[trial]
fn text_typed_beside_a_composition_stays_in_order() {
    let typed = |text: &str| Event::Text(text.to_owned());
    let marked = |text: &str| Event::Ime(preedit(text));
    let done = |text: &str| Event::Ime(commit(text));
    let cases: [(&[&[Event]], &str); _] = [
        // Typed before the composition starts.
        (&[&[typed("3"), marked("7")], &[marked(""), done("7")]], "37"),
        (&[&[typed("3"), typed("4"), marked("7")], &[done("7")]], "347"),
        (&[&[typed("3"), marked("7")], &[marked("")]], "3"),
        (&[&[typed("3"), marked("7"), marked(""), done("7")]], "37"),
        (&[&[Event::Paste("5".to_owned()), marked("7")], &[done("7")]], "57"),
        // Typed before text that is committed with nothing marked.
        (&[&[typed("3"), done("7")]], "37"),
        (&[&[typed("3"), done("7"), typed("4")]], "374"),
        // Typed while the composition runs, and its end in a later frame or in the same one.
        (&[&[marked("7")], &[typed("8")], &[done("")]], "8"),
        (&[&[marked("7")], &[typed("8")], &[done("8")]], "8"),
        (&[&[marked("7")], &[typed("8"), done("")]], "8"),
        (&[&[marked("7")], &[typed("35"), Event::Ime(ImeEvent::DeleteSurrounding { before_chars: 1, after_chars: 0 })]], "3"),
        (&[&[marked("7")], &[typed("8"), done("8")]], "8"),
        (&[&[marked("7"), typed("7"), done("7")]], "7"),
        // The next composition starts behind it.
        (&[&[marked("7")], &[typed("7"), marked("8")], &[marked(""), done("8")]], "78"),
        (&[&[marked("7")], &[typed("7")], &[marked("7")], &[done("7")]], "77"),
        // A paste keeps the marked text, and the text typed after the paste follows both.
        (&[&[marked("7")], &[Event::Paste("5".to_owned()), typed("8")]], "758"),
        (&[&[marked("7"), Event::Paste("5".to_owned()), typed("8")]], "758"),
        // Backspace can delete the replacement in the next frame. A matching commit in a later frame inserts text again.
        (&[&[marked("7")], &[typed("8")], &[key_press(Key::Backspace, Modifiers::NONE)]], ""),
        (&[&[marked("7")], &[typed("8")], &[], &[done("8")]], "88"),
    ];
    for (row, (frames, insert)) in cases.into_iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let case = format!("{kind:?}, {selected:?}, {frames:?}");
        let mut typing = Typing::new(kind, selected);
        for events in frames {
            typing.fixture.frame(events.to_vec());
        }
        typing.fixture.settle();
        assert_eq!(typing.text(), selected.with(insert), "{case}");
        typing.fixture.type_text("9").settle();
        assert_eq!(typing.text(), selected.with(&format!("{insert}9")), "typing after {case}");
        assert_eq!(typing.value(), typing.text(), "the app's value after {case}");
    }
}

/// A Backspace before a composition in the same frame deletes the text that stood there, and leaves the composed text.
#[trial]
fn a_backspace_before_a_composition_deletes_the_text_before_it() {
    for (kind, selected) in FIELDS {
        let mut typing = Typing::new(kind, selected);
        typing.fixture.frame(vec![Event::Text("35".to_owned())]).settle();
        typing.fixture.frame(vec![key_press(Key::Backspace, Modifiers::NONE), Event::Ime(preedit("7"))]).settle();
        typing.send(&[&[preedit(""), commit("7")]]);
        assert_eq!((typing.text(), typing.value()), (selected.with("37"), selected.with("37")), "{kind:?}, {selected:?}");
    }
}

/// One Undo takes back the composed text and brings back the text it replaced, however long the composition rested.
#[trial]
fn one_undo_brings_back_the_text_a_composition_replaced() {
    for (row, (rest, insert)) in [(3.0, "7"), (0.0, "7"), (3.0, ""), (0.0, "78"), (0.0, "")].into_iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let mut typing = Typing::new(kind, selected);
        typing.fixture.advance(2.0).settle();
        typing.send(&[&[preedit("7")]]);
        typing.fixture.advance(rest).settle();
        typing.send(&[&[preedit(""), commit(insert)]]);
        assert_eq!(typing.text(), selected.with(insert), "{kind:?}, {selected:?}, rested {rest} s");
        typing.fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(typing.text(), START, "undone: {kind:?}, {selected:?}, rested {rest} s, committed {insert:?}");
    }
}

/// Undo while text is composed, as from a menu, takes back the composition alone: the text is as before it, one change
/// for the app at most, and typing replaces the selection again. What the input method still sends is dropped.
#[trial]
fn undo_while_composing_takes_back_the_composition() {
    for (kind, selected) in FIELDS {
        let case = format!("{kind:?}, {selected:?}");
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        typing.fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!((typing.text(), typing.value()), (START.to_owned(), START.to_owned()), "{case}");
        typing.send(&[&[preedit(""), commit("7")]]);
        assert_eq!((typing.text(), typing.value()), (START.to_owned(), START.to_owned()), "a late commit, {case}");
        typing.fixture.type_text("9").settle();
        assert_eq!(typing.text(), selected.with("9"), "typing after it, {case}");
    }
}

/// A press inside the field ends the composition with its text kept as typed, in the selection's place, and moves the
/// caret. What the input method still sends for it is dropped.
#[trial]
fn a_press_inside_the_field_keeps_the_composed_text_in_the_selections_place() {
    for (row, (kind, selected)) in FIELDS.into_iter().enumerate() {
        let at_start = row % 2 == 1;
        let case = format!("{kind:?}, {selected:?}, at the start: {at_start}");
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        let rect = typing.fixture.by_label("Field").expect("the field").rect;
        let x = if at_start { rect.left() + 10.0 } else { rect.center().x };
        let press = egui::pos2(x, rect.top() + rect.height().min(24.0) / 2.0);
        typing.fixture.click_at(press).settle();
        assert_eq!((typing.text(), typing.value()), (selected.with("7"), selected.with("7")), "{case}");
        typing.send(&[&[preedit(""), commit("7")]]);
        assert_eq!(typing.value(), selected.with("7"), "a late commit, {case}");
        // The caret is where the same press puts it in a field that held this text before.
        let mut held = Typing::new(kind, Selected::Nothing);
        *held.value.borrow_mut() = selected.with("7");
        held.fixture.settle().click_at(press).settle();
        for typing in [&mut typing, &mut held] {
            typing.fixture.type_text("9").settle();
        }
        assert_eq!(typing.text(), held.text(), "typing at the press, {case}");
        assert_ne!(typing.text(), selected.with("7"), "typing at the press, {case}");
    }
}

/// An edit command while text is composed acts on the text as shown: the composition ends first, its text kept as typed.
/// Copy and Redo leave the composition and the app's value alone.
#[trial]
fn edit_commands_while_composing_act_on_the_text_as_shown() {
    type Value = fn(Selected) -> String;
    let redo = key_press(Key::Z, Modifiers::COMMAND | Modifiers::SHIFT);
    // What the app has after the command, and after a late commit and a typed "9".
    let commands: [(&str, Event, Value, Value); 5] = [
        ("copy", Event::Copy, |_| START.to_owned(), |selected| selected.with("79")),
        ("redo", redo, |_| START.to_owned(), |selected| selected.with("79")),
        ("paste", Event::Paste("5".into()), |selected| selected.with("75"), |selected| selected.with("759")),
        ("cut", Event::Cut, |selected| selected.with("7"), |selected| selected.with("79")),
        ("select all", key_press(Key::A, Modifiers::COMMAND), |selected| selected.with("7"), |_| "9".to_owned()),
    ];
    for (row, (name, event, after, typed)) in commands.into_iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let case = format!("{name}, {kind:?}, {selected:?}");
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        typing.fixture.frame(vec![event]).settle();
        assert_eq!(typing.value(), after(selected), "{case}");
        typing.send(&[&[preedit(""), commit("7")]]);
        typing.fixture.type_text("9").settle();
        assert_eq!(typing.value(), typed(selected), "typing after {case}");
    }
}

/// A selection or caret an assistive technology sets in the text shown while composing stays there when a command, the app
/// or the window being left ends the composition with its text kept, and the next edit acts on it. A masked field gives such
/// a technology no text to select in.
#[trial]
fn a_selection_set_while_composing_stays_when_the_composition_ends() {
    #[derive(Debug)]
    enum Edit {
        Cut,
        Paste,
        /// The app replaces the selection.
        App,
        /// The window loses the focus and gets it back, and "5" is typed.
        Window,
    }
    // Whether the last character shown is selected, else the caret is put at the start: not in the field whose whole text is
    // selected, as the composing text begins there and a caret at it goes behind it.
    let edits = [
        (Edit::Paste, true),
        (Edit::Cut, true),
        (Edit::Window, true),
        (Edit::Cut, true),
        (Edit::Window, true),
        (Edit::App, true),
        (Edit::Paste, false),
        (Edit::Window, false),
    ];
    let fields = FIELDS.into_iter().filter(|(kind, _)| *kind != Kind::Masked).cycle();
    for ((edit, last), (kind, selected)) in edits.into_iter().zip(fields) {
        let case = format!("{edit:?}, the last character selected: {last}, {kind:?}, {selected:?}");
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        let shown = selected.with("7");
        let range = if last { shown.len() - 1..shown.len() } else { 0..0 };
        let request = typing.request_selection(range.start, range.end);
        typing.fixture.frame(vec![request]).settle();
        match edit {
            Edit::Cut => typing.fixture.frame(vec![Event::Cut]),
            Edit::Paste => typing.fixture.frame(vec![Event::Paste("5".into())]),
            Edit::App => {
                typing.insert.set(Some("5"));
                typing.fixture.frame(Vec::new())
            }
            Edit::Window => {
                typing.fixture.frame(vec![Event::WindowFocused(false)]).settle();
                assert_eq!(typing.value(), shown, "{case}");
                typing.fixture.frame(vec![Event::WindowFocused(true)]).settle().type_text("5")
            }
        };
        typing.fixture.settle();
        let mut expected = shown;
        expected.replace_range(range, if matches!(edit, Edit::Cut) { "" } else { "5" });
        assert_eq!(typing.value(), expected, "{case}");
    }
}

/// Text typed just before a composition is a step of its own: Undo takes back the composition and leaves the typing.
#[trial]
fn undo_after_a_composition_keeps_the_text_typed_just_before_it() {
    for (kind, selected) in FIELDS {
        let mut typing = Typing::new(kind, selected);
        typing.fixture.type_text("9");
        typing.send(&[&[preedit("7")]]);
        typing.fixture.advance(3.0).settle();
        typing.send(&[&[preedit(""), commit("7")]]);
        assert_eq!(typing.text(), selected.with("97"), "{kind:?}, {selected:?}");
        typing.fixture.key(Key::Z, Modifiers::COMMAND).settle();
        assert_eq!(typing.text(), selected.with("9"), "undone, {kind:?}, {selected:?}");
    }
}

/// The app puts another value in while text is composed: text composed over the whole old text stands in place of the
/// whole new one, and text composed over a part of it is added where it was.
#[trial]
fn a_new_value_while_composing_loses_none_of_its_text_to_a_part_selected_before() {
    for (kind, selected) in FIELDS {
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        *typing.value.borrow_mut() = "5678".to_owned();
        typing.fixture.settle();
        typing.send(&[&[preedit(""), commit("7")]]);
        let expected = if matches!(selected, Selected::All) { "7" } else { "57678" };
        assert_eq!(typing.value(), expected, "{kind:?}, {selected:?}");
    }
}

/// Composing text that stood in place of a part of the old value stands in place of nothing in a new one the app puts in. A
/// range selected behind it does not grow over that text: the next edit goes behind the composing text.
#[trial]
fn a_new_value_while_composing_loses_none_of_its_text_to_a_selection_set_before() {
    for (kind, selected) in [(Kind::Line, Selected::Forward), (Kind::Lines, Selected::Backward), (Kind::NumericOnly, Selected::Backward)] {
        for (new, expected) in [("56789", "5756789"), ("5", "575")] {
            let mut typing = Typing::new(kind, selected);
            typing.send(&[&[preedit("7")]]);
            let shown = selected.with("7").len();
            let request = typing.request_selection(shown - 1, shown);
            typing.fixture.frame(vec![request]).settle();
            *typing.value.borrow_mut() = new.to_owned();
            typing.fixture.settle();
            typing.fixture.frame(vec![Event::Paste("5".into())]).settle();
            assert_eq!(typing.value(), expected, "{kind:?}, {selected:?}, {new}");
        }
    }
}

/// While text is composed the field shows it in the selection's place, and the app keeps its value: it sees one
/// change, when the composition ends.
#[trial]
fn the_app_sees_no_change_until_the_composition_ends() {
    for (kind, selected) in FIELDS {
        let mut typing = Typing::new(kind, selected);
        for composing in ["7", "78"] {
            typing.send(&[&[preedit(composing)]]);
            assert_eq!(typing.value(), START, "{kind:?}, {selected:?}, composing {composing}");
            if kind != Kind::Masked {
                assert_eq!(typing.text(), selected.with(composing), "{kind:?}, {selected:?}, composing {composing}");
            }
        }
        typing.send(&[&[preedit(""), commit("78")]]);
        assert_eq!(typing.value(), selected.with("78"), "{kind:?}, {selected:?}");
    }
}

/// Text still composed when the focus leaves is kept as typed, in the selection's place.
#[trial]
fn composed_text_left_by_the_focus_replaces_the_selection() {
    for (kind, selected) in FIELDS {
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        let other = typing.fixture.by_label("Other").expect("the other field");
        typing.fixture.click(&other).settle();
        assert_eq!(typing.value(), selected.with("7"), "{kind:?}, {selected:?}");
    }
}

/// Text still composed when the window loses the focus is kept as typed, in the selection's place, whatever the platform
/// does to the composition behind the focus event: X11 sends nothing, Wayland clears the preedit, others may commit.
/// Back in the window, a new composition goes on after it.
#[trial]
fn composed_text_left_by_the_window_replaces_the_selection() {
    let away = Event::WindowFocused(false);
    let composing = Event::Ime(preedit("7"));
    let cleared = Event::Ime(preedit(""));
    let committed = Event::Ime(commit("7"));
    let endings = [
        vec![vec![composing.clone()], vec![away.clone()]],
        vec![vec![composing.clone(), away.clone()]],
        vec![vec![composing.clone()], vec![away.clone(), cleared.clone()]],
        vec![vec![composing.clone()], vec![away.clone(), cleared.clone(), committed.clone()]],
        // The input method committed it before the window lost the focus.
        vec![vec![composing], vec![cleared, committed, away]],
    ];
    for (row, ending) in endings.into_iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let case = format!("{kind:?}, {selected:?}, {ending:?}");
        let mut typing = Typing::new(kind, selected);
        // The platform completes the latest reset it was asked for once the window has the focus again.
        let mut reset = None;
        for events in ending.into_iter().chain(vec![Vec::new(); 3]) {
            reset = typing.fixture.frame(events).ime().and_then(|ime| ime.reset).or(reset);
        }
        assert_eq!((typing.text(), typing.value()), (selected.with("7"), selected.with("7")), "{case}");
        let completed = reset.map(|request_id| Event::ImeResetCompleted { request_id });
        typing.fixture.frame(std::iter::once(Event::WindowFocused(true)).chain(completed).collect()).settle();
        typing.send(&[&[preedit("8")], &[preedit(""), commit("8")]]);
        assert_eq!(typing.value(), selected.with("78"), "composing again after {case}");
    }
}

/// Another event of the frame in which the window loses the focus ends the composition too. Whichever comes first, the
/// composed text is in the field once, or not at all where the other event replaced it.
fn check_window_left_beside_another_event(window_first: bool) {
    type Other = fn(&Typing) -> Event;
    // What the app has after the frame.
    type After = fn(Selected, bool) -> String;
    let others: [(&str, Other, After); 7] = [
        ("set value", |typing| typing.request(Action::SetValue, ActionData::Value("5678".into())), |_, _| "5678".to_owned()),
        (
            "replace the selected text",
            |typing| typing.request(Action::ReplaceSelectedText, ActionData::Value("5".into())),
            |selected, window_first| selected.with(if window_first { "75" } else { "5" }),
        ),
        ("select", Typing::request_caret_at_start, |selected, _| selected.with("7")),
        ("paste", |_| Event::Paste("5".into()), |selected, _| selected.with("75")),
        ("select all", |_| key_press(Key::A, Modifiers::COMMAND), |selected, _| selected.with("7")),
        ("arrow", |_| key_press(Key::ArrowLeft, Modifiers::NONE), |selected, _| selected.with("7")),
        (
            "press",
            |typing| pointer::press(typing.fixture.by_label("Other").expect("the other field").rect.center()),
            |selected, _| selected.with("7"),
        ),
    ];
    for (row, (name, other, after)) in others.into_iter().enumerate() {
        let (kind, selected) = field_of_row(row);
        let case = format!("{name}, the window first: {window_first}, {kind:?}, {selected:?}");
        let mut typing = Typing::new(kind, selected);
        let over = typing.fixture.by_label("Other").expect("the other field").rect.center();
        typing.fixture.frame(vec![pointer::moved(over)]);
        typing.send(&[&[preedit("7")]]);
        let mut events = vec![other(&typing), Event::WindowFocused(false)];
        if window_first {
            events.reverse();
        }
        typing.fixture.frame(events).settle();
        assert_eq!(typing.value(), after(selected, window_first), "{case}");
        typing.send(&[&[preedit(""), commit("7")]]);
        assert_eq!(typing.value(), after(selected, window_first), "a late commit, {case}");
    }
}

#[trial]
fn the_window_left_behind_another_event_adds_no_second_copy_of_the_composed_text() {
    check_window_left_beside_another_event(false);
}

#[trial]
fn the_window_left_before_another_event_keeps_the_composed_text_for_it() {
    check_window_left_beside_another_event(true);
}

/// The number the view of [`composed_text_in_a_settled_view_is_kept_when_the_window_is_left`] edits.
#[derive(MemoProps)]
struct NumberView<'a> {
    value: Bind<'a, Option<f64>>,
}

/// A view with the focus in it that has settled, so the framework adds its last run again, runs when the window loses
/// the focus: the field ends the composition, although no other event comes (X11).
#[trial]
fn composed_text_in_a_settled_view_is_kept_when_the_window_is_left() {
    let value = Rc::new(RefCell::new(Tracked::new(Some(1234.0))));
    let held = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = held.borrow_mut();
        MemoView::new("number", NumberView { value: bind_tracked!(value) }, |props, ui| {
            NumberField::new("Field", props.value.reborrowed()).show(ui);
        })
        .show(ui);
    });
    fixture.settle();
    let field = fixture.by_label("Field").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).settle();
    fixture.frame(vec![Event::Ime(preedit("7"))]).settle();
    fixture.frame(Vec::new());
    let replays = last_frame_memo_runs(fixture.ctx()).iter().any(|(_, _, run)| *run == MemoRun::Replayed);
    assert!(replays, "the view with the composition in it has settled");
    fixture.frame(vec![Event::WindowFocused(false)]).settle();
    assert_eq!(**value.borrow(), Some(7.0));
}

/// A number field with a text of its own for rest (`NumberField::format`) puts the composed text into its number, not into
/// that text, however the composition ends beside a press on another field.
#[trial]
fn composed_text_left_by_the_focus_goes_into_the_number_not_the_text_shown_at_rest() {
    let ends: [&[Event]; 3] = [&[], &[Event::Ime(preedit("")), Event::Ime(commit("7"))], &[Event::WindowFocused(false)]];
    for before in ends {
        let value = Rc::new(Cell::new(Some(1234.0)));
        let held = value.clone();
        let mut other = String::new();
        let mut fixture = Fixture::new(move |ui| {
            TextField::new("Other", Bind::bound(&mut other)).show(ui);
            let mut number = held.get();
            NumberField::new("Field", Bind::bound(&mut number)).format(|value| format!("about {value} points")).show(ui);
            held.set(number);
        });
        fixture.settle();
        let field = fixture.by_label("Field").expect("the field");
        fixture.click(&field).settle();
        fixture.key(Key::Home, Modifiers::NONE).settle();
        fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
        for _ in 0..2 {
            fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
        }
        let other = fixture.by_label("Other").expect("the other field").rect.center();
        fixture.frame(vec![pointer::moved(other)]);
        fixture.frame(vec![Event::Ime(preedit("7"))]).settle();
        fixture.frame(before.iter().cloned().chain([pointer::press(other)]).collect()).settle();
        assert_eq!(value.get(), Some(174.0), "{before:?}, then the press");
    }
}

/// The field writes its unchanged value another way while text is composed over a part of it: the composed text takes the
/// place of none of the new characters, as none of them was selected.
#[trial]
fn a_value_written_another_way_while_composing_loses_none_of_its_text() {
    let (value, decimals) = (Rc::new(Cell::new(Some(1234.0))), Rc::new(Cell::new(0)));
    let (held, places) = (value.clone(), decimals.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut number = held.get();
        NumberField::new("Field", Bind::bound(&mut number)).fixed_decimals(places.get()).show(ui);
        held.set(number);
    });
    fixture.settle();
    let field = fixture.by_label("Field").expect("the field");
    fixture.click(&field).settle();
    fixture.key(Key::Home, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    fixture.frame(vec![Event::Ime(preedit("7"))]).settle();
    decimals.set(2);
    fixture.settle();
    fixture.frame(vec![Event::Ime(preedit("")), Event::Ime(commit("7"))]).settle();
    assert_eq!(value.get(), Some(17234.0));
}

/// Text the app puts in the selection's place ends the composition: the composed text is kept as typed, or as the input
/// method commits it in that same pass, and the app's text comes behind it.
#[trial]
fn text_the_app_inserts_while_composing_goes_behind_the_composed_text() {
    for (events, composed) in [(Vec::new(), "7"), (vec![preedit(""), commit("8")], "8"), (vec![preedit("78")], "78")] {
        let (kind, selected) = (Kind::Line, Selected::Forward);
        let mut typing = Typing::new(kind, selected);
        typing.send(&[&[preedit("7")]]);
        typing.insert.set(Some("5"));
        typing.fixture.frame(events.iter().cloned().map(Event::Ime).collect()).settle();
        assert_eq!(typing.value(), selected.with(&format!("{composed}5")), "in the pass of the insertion: {events:?}");
    }
}

/// A field that turns read-only while text is composed in it drops the composition and shows its value from that frame on,
/// also when the focus left it the frame before.
#[trial]
fn a_field_made_read_only_while_composing_shows_its_value() {
    for (row, (kind, selected)) in FIELDS.into_iter().chain(FIELDS).enumerate() {
        let left = row % 2 == 1;
        let mut typing = Typing::new(kind, selected);
        let other = typing.fixture.by_label("Other").expect("the other field").rect.center();
        typing.fixture.frame(vec![pointer::moved(other)]);
        typing.send(&[&[preedit("7")]]);
        if left {
            typing.fixture.frame(vec![pointer::press(other)]);
        }
        typing.read_only.set(true);
        for frame in ["the first frame", "settled"] {
            typing.fixture.frame(Vec::new());
            let shown = (typing.text(), typing.value());
            assert_eq!(shown, (START.to_owned(), START.to_owned()), "{kind:?}, {selected:?}, the focus left: {left}, {frame}");
            typing.fixture.settle();
        }
    }
}
