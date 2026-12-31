//! A toolbar's Undo and Redo act in the focused text field while it has a step for them, and otherwise go on to the
//! app's command, whose state then enables the button; the press keeps the focus in the field either way. A menu's
//! edit commands act in the focused field too. Typing that Enter or a step key handed to the app is the app's to undo.

use craft_ui::bars::{BarItem, BarItems};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::Text;
use craft_ui::runtime::commands::{self, CommandRef, CommandSet as _, CommandState, EditCommands, FireSource};
use craft_ui::runtime::frame;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::{NumberField, TextField};
use egui::{Event, Id, ImeEvent, Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The label the command's definition gives its toolbar button.
fn label_of(command: EditCommands) -> String {
    let id = CommandRef::from(command).id;
    let defs = EditCommands::defs().expect("the edit commands define");
    defs.into_iter().find(|def| def.command.id == id).map(|def| def.label).expect("the edit command has a definition")
}

/// A title, then a text field holding "hello" over a toolbar with Undo and Redo; the field is the first stop, so Tab
/// focuses it.
struct Rig {
    fixture: Fixture,
    text: Rc<RefCell<String>>,
    field: Rc<Cell<Option<Id>>>,
    /// A menu pick the next frame fires, and whether in the UI (after the title, before the field, as the window's own
    /// menu bar runs) or before it (as a host dispatches a system menu before the app's UI).
    menu: Rc<Cell<Option<(EditCommands, bool)>>>,
}

/// The rig with the field focused and the app's Undo and Redo in `app_can_undo`'s state.
fn rig(app_can_undo: bool) -> Rig {
    let text = Rc::new(RefCell::new("hello".to_owned()));
    let field = Rc::new(Cell::new(None));
    let menu = Rc::new(Cell::new(None));
    let (held, id, pick) = (text.clone(), field.clone(), menu.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (pick, ctx) = (pick.take(), ui.ctx().clone());
        let fire = |in_ui| {
            if let Some((command, _)) = pick.filter(|&(_, at)| at == in_ui) {
                commands::fire(&ctx, command, FireSource::Menu);
            }
        };
        fire(false);
        Text::new("Title").show(ui);
        fire(true);
        id.set(Some(TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).id_salt("name").show(ui).response.id));
        BarItems::new(vec![BarItem::new(EditCommands::Undo), BarItem::new(EditCommands::Redo)]).show(ui);
    });
    for command in [EditCommands::Undo, EditCommands::Redo] {
        fixture.command_state(command, CommandState::new().enabled(app_can_undo));
    }
    fixture.room(Vec2::new(600.0, 200.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.settle();
    let rig = Rig { fixture, text, field, menu };
    assert!(rig.focus_in_the_field(), "Tab focuses the field");
    rig
}

impl Rig {
    fn focus_in_the_field(&self) -> bool {
        self.fixture.focused_stop().map(|(id, _)| id) == self.field.get()
    }

    /// Whether the toolbar shows the button of `command` disabled.
    fn disabled(&self, command: EditCommands) -> bool {
        let label = label_of(command);
        let button = self.fixture.by_label(&label).unwrap_or_else(|| panic!("the toolbar shows {label}"));
        self.fixture.tree().is_disabled_key(button.node)
    }

    /// Presses the toolbar's button of `command` and returns the ids of the app's Undo and Redo that the press fired.
    fn press(&mut self, command: EditCommands) -> Vec<String> {
        frame::take_output(self.fixture.ctx());
        let label = label_of(command);
        let button = self.fixture.by_label(&label).unwrap_or_else(|| panic!("the toolbar shows {label}"));
        self.fixture.click(&button);
        self.fixture.settle();
        let history = [EditCommands::Undo, EditCommands::Redo].map(|command| CommandRef::from(command).id);
        frame::take_output(self.fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).filter(|id| history.contains(id)).collect()
    }
}

/// With typing in the focused field, the toolbar's Undo takes it back in the field and Redo puts it back, even while
/// the app has nothing to undo: the field's step enables the buttons, neither reaches the app, and the field keeps the
/// focus.
#[trial]
fn the_arrows_undo_and_redo_typing_in_the_pane() {
    let mut rig = rig(false);
    assert!(rig.disabled(EditCommands::Undo), "with no typing and nothing for the app to undo, Undo is disabled");
    rig.fixture.type_text("abc");
    // The typing run ends, so one undo takes back all of it.
    rig.fixture.advance(2.0);
    rig.fixture.settle();
    assert_eq!(*rig.text.borrow(), "helloabc", "the typing reaches the field");
    assert!(!rig.disabled(EditCommands::Undo), "the field's step enables the toolbar's Undo");

    assert_eq!(rig.press(EditCommands::Undo), Vec::<String>::new(), "Undo with a step in the field fires nothing of the app's");
    assert_eq!(*rig.text.borrow(), "hello", "the toolbar's Undo takes back the typing in the field");
    assert!(rig.focus_in_the_field(), "the press keeps the focus in the field");
    assert!(!rig.disabled(EditCommands::Redo), "the undone typing enables Redo");

    assert_eq!(rig.press(EditCommands::Redo), Vec::<String>::new(), "Redo with a step in the field fires nothing of the app's");
    assert_eq!(*rig.text.borrow(), "helloabc", "the toolbar's Redo puts the typing back");
    assert!(rig.focus_in_the_field(), "the press keeps the focus in the field");
}

/// With no step in the focused field, Undo is the app's: the app's state enables the toolbar's Undo, a press fires the
/// app's command, and the field's text and focus stay.
#[trial]
fn undo_with_no_step_in_the_field_runs_the_app_command() {
    let mut rig = rig(true);
    assert!(!rig.disabled(EditCommands::Undo), "the app's Undo enables the toolbar's though the field has nothing to undo");
    let undo = CommandRef::from(EditCommands::Undo).id;
    assert_eq!(rig.press(EditCommands::Undo), vec![undo], "the press runs the app's Undo");
    assert_eq!(*rig.text.borrow(), "hello", "the field's text stays");
    assert!(rig.focus_in_the_field(), "the press keeps the focus in the field");

    // With the app's Undo disabled too, nothing answers for it.
    rig.fixture.command_state(EditCommands::Undo, CommandState::new().enabled(false));
    rig.fixture.settle();
    assert!(rig.disabled(EditCommands::Undo), "with neither the field nor the app able to undo, the toolbar's Undo is disabled");
}

/// While text is composed in the field, Undo and Redo are the field's, though it has no step for them: Redo does nothing,
/// Undo takes the composition back, and neither runs the app's command, whether a toolbar, a menu or a key gave it.
#[trial]
fn undo_and_redo_while_text_is_composed_stay_in_the_field() {
    let history = [EditCommands::Undo, EditCommands::Redo].map(|command| CommandRef::from(command).id);
    let fired = |rig: &Rig| -> Vec<String> {
        frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|fired| fired.command.id).filter(|id| history.contains(id)).collect()
    };
    for from in ["the toolbar", "a menu before the UI", "a menu in the UI", "a key"] {
        let mut rig = rig(true);
        rig.fixture.frame(vec![Event::Ime(ImeEvent::Preedit { text: "7".to_owned(), active_range_chars: None })]).settle();
        for (command, shown) in [(EditCommands::Redo, "hello7"), (EditCommands::Undo, "hello")] {
            let ran = match from {
                "the toolbar" => rig.press(command),
                "a key" => {
                    frame::take_output(rig.fixture.ctx());
                    let shift = if command == EditCommands::Redo { Modifiers::SHIFT } else { Modifiers::NONE };
                    rig.fixture.key(Key::Z, Modifiers::COMMAND | shift).settle();
                    fired(&rig)
                }
                _ => {
                    frame::take_output(rig.fixture.ctx());
                    rig.menu.set(Some((command, from == "a menu in the UI")));
                    rig.fixture.settle();
                    fired(&rig)
                }
            };
            assert_eq!(ran, Vec::<String>::new(), "{command:?} from {from} runs nothing of the app's");
            let field = rig.fixture.by_label("Name").expect("the field");
            assert_eq!(rig.fixture.tree().value_of(field.node), Some(shown), "after {command:?} from {from}");
            assert_eq!(*rig.text.borrow(), "hello", "the app's value after {command:?} from {from}");
        }
    }
}

/// Enter hands the typing to the app as a committed value, which the app's Undo takes back. With the focus still in the
/// field, Cmd+Z and the toolbar's Undo then run the app's Undo and leave the field's text as committed, instead of
/// putting the text from before the typing back into the field.
#[trial]
fn undo_after_enter_commits_the_typing_runs_the_app_command() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    for by_key in [true, false] {
        let mut rig = rig(true);
        rig.fixture.type_text("abc");
        rig.fixture.advance(2.0);
        rig.fixture.settle();
        rig.fixture.key(Key::Enter, Modifiers::NONE);
        rig.fixture.settle();
        assert_eq!(*rig.text.borrow(), "helloabc", "Enter commits the typing");
        assert!(rig.focus_in_the_field(), "the field keeps the focus after Enter");
        let fired = if by_key {
            frame::take_output(rig.fixture.ctx());
            rig.fixture.key(Key::Z, Modifiers::COMMAND);
            rig.fixture.settle();
            let fired = frame::take_output(rig.fixture.ctx()).fired;
            fired.into_iter().map(|fired| fired.command.id).filter(|id| *id == undo).collect()
        } else {
            rig.press(EditCommands::Undo)
        };
        let how = if by_key { "Cmd+Z" } else { "the toolbar's Undo" };
        assert_eq!(fired, vec![undo.clone()], "{how} runs the app's Undo");
        assert_eq!(*rig.text.borrow(), "helloabc", "{how} leaves the committed text in the field");
        assert!(rig.focus_in_the_field(), "{how} keeps the focus in the field");
    }
}

/// The app sets the focused field's value, and a paste arrives in the same pass. The paste is the field's own edit:
/// Cmd+Z takes it back to the app's value in the field and does not run the app's Undo.
#[trial]
fn undo_takes_back_a_paste_in_the_pass_the_value_changed() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    let mut rig = rig(true);
    *rig.text.borrow_mut() = "world".to_owned();
    rig.fixture.frame(vec![Event::Paste("xyz".to_owned())]).settle();
    assert_ne!(*rig.text.borrow(), "world", "the paste reaches the field");
    frame::take_output(rig.fixture.ctx());
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let fired: Vec<String> = frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
    assert_eq!(fired, Vec::<String>::new(), "Cmd+Z with the paste to take back runs nothing of the app's");
    assert_eq!(*rig.text.borrow(), "world", "Cmd+Z takes back the paste");
    assert!(rig.focus_in_the_field(), "Cmd+Z keeps the focus in the field");
}

/// The app puts a shorter value in the focused field, whose caret was past the new end, and Cmd+Z arrives in the same
/// pass. The field has no edit of its own to take back, so Cmd+Z runs the app's Undo.
#[trial]
fn undo_in_the_pass_a_shorter_value_arrives_runs_the_app_command() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    let mut rig = rig(true);
    rig.fixture.key(Key::End, Modifiers::NONE).settle();
    *rig.text.borrow_mut() = "hi".to_owned();
    frame::take_output(rig.fixture.ctx());
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let fired: Vec<String> = frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
    assert_eq!(fired, vec![undo.clone()], "Cmd+Z runs the app's Undo");
    assert_eq!(*rig.text.borrow(), "hi", "Cmd+Z leaves the app's value in the field");
}

/// Enter commits the typing, and a paste arrives in the very next pass. The paste is the field's own edit: Cmd+Z takes
/// it back to the committed text and does not run the app's Undo.
#[trial]
fn undo_takes_back_a_paste_in_the_pass_after_enter() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    let mut rig = rig(true);
    rig.fixture.type_text("abc");
    rig.fixture.advance(2.0);
    rig.fixture.settle();
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    rig.fixture.frame(vec![enter(true)]);
    rig.fixture.frame(vec![enter(false), Event::Paste("xyz".to_owned())]).settle();
    assert_eq!(*rig.text.borrow(), "helloabcxyz", "Enter commits the typing and the paste follows it");
    frame::take_output(rig.fixture.ctx());
    rig.fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let fired: Vec<String> = frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
    assert_eq!(fired, Vec::<String>::new(), "Cmd+Z with the paste to take back runs nothing of the app's");
    assert_eq!(*rig.text.borrow(), "helloabc", "Cmd+Z takes back the paste, to the committed text");
    assert!(rig.focus_in_the_field(), "Cmd+Z keeps the focus in the field");
}

/// Typing, a paste or a composition and the Undo after it arrive in one frame, with a Redo or more typing after them in
/// some. The field takes its own edit back and puts it again, the typing after the Undo stays, and the app's enabled
/// Undo and Redo do not run.
#[trial]
fn undo_in_the_frame_of_the_edit_takes_it_back_in_the_field() {
    let history = [EditCommands::Undo, EditCommands::Redo].map(|command| CommandRef::from(command).id);
    let chord = |modifiers| Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers };
    let (undo, redo) = (chord(Modifiers::COMMAND), chord(Modifiers::COMMAND | Modifiers::SHIFT));
    let preedit = Event::Ime(ImeEvent::Preedit { text: "k".to_owned(), active_range_chars: None });
    let edits = [
        ("typing", vec![Event::Text("abc".to_owned())], "helloabc"),
        ("a paste", vec![Event::Paste("xyz".to_owned())], "helloxyz"),
        ("a composition", vec![preedit, Event::Ime(ImeEvent::Commit("k".to_owned()))], "hellok"),
    ];
    for (how, edit, edited) in edits {
        let after = [
            ("Undo", vec![undo.clone()], "hello"),
            ("Undo and Redo", vec![undo.clone(), redo.clone()], edited),
            ("Undo and typing", vec![undo.clone(), Event::Text("s".to_owned())], "hellos"),
        ];
        for (keys, after, text) in after {
            let mut rig = rig(true);
            frame::take_output(rig.fixture.ctx());
            rig.fixture.frame(edit.iter().cloned().chain(after).collect()).settle();
            let fired: Vec<String> =
                frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| history.contains(id)).collect();
            assert_eq!(fired, Vec::<String>::new(), "{how}, then {keys} in one frame runs nothing of the app's");
            assert_eq!(*rig.text.borrow(), text, "the field after {how}, then {keys} in one frame");
            assert!(rig.focus_in_the_field(), "{how}, then {keys} keeps the focus in the field");
        }
    }
}

/// Enter commits the typing, and Select All or a caret move follows with the focus still in the field. The field's text
/// has not changed since Enter, so Cmd+Z and Cmd+Shift+Z run the app's Undo and Redo instead of only putting the caret
/// back, and the field's text stays as committed.
#[trial]
fn undo_after_enter_and_a_caret_move_runs_the_app_command() {
    let history = [EditCommands::Undo, EditCommands::Redo].map(|command| CommandRef::from(command).id);
    for (key, modifiers) in [(Key::A, Modifiers::COMMAND), (Key::Home, Modifiers::NONE)] {
        let mut rig = rig(true);
        rig.fixture.type_text("abc");
        rig.fixture.advance(2.0);
        rig.fixture.settle();
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        rig.fixture.key(key, modifiers).settle();
        for (redo, chord) in [(false, Modifiers::COMMAND), (true, Modifiers::COMMAND | Modifiers::SHIFT)] {
            frame::take_output(rig.fixture.ctx());
            rig.fixture.key(Key::Z, chord).settle();
            let fired: Vec<String> =
                frame::take_output(rig.fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| history.contains(id)).collect();
            let how = if redo { "Cmd+Shift+Z" } else { "Cmd+Z" };
            assert_eq!(fired, vec![history[usize::from(redo)].clone()], "{how} after {key:?} runs the app's command");
            assert_eq!(*rig.text.borrow(), "helloabc", "{how} after {key:?} leaves the committed text in the field");
            assert!(rig.focus_in_the_field(), "{how} keeps the focus in the field");
        }
    }
}

/// The Up arrow steps a focused number field's value, after committing any typing first. The app's Undo takes back
/// a step, so Cmd+Z with the focus still in the field runs the app's Undo and leaves the field's value as stepped,
/// with or without typing before the steps, instead of putting an earlier text back into the field as a new value.
#[trial]
fn undo_after_a_step_key_runs_the_app_command() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    for typed in [true, false] {
        let value = Rc::new(Cell::new(Some(10.0_f64)));
        let held = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut shown = held.get();
            NumberField::new("Size", Bind::bound(&mut shown)).id_salt("size").show(ui);
            held.set(shown);
        });
        for command in [EditCommands::Undo, EditCommands::Redo] {
            fixture.command_state(command, CommandState::new().enabled(true));
        }
        fixture.settle();
        let field = fixture.by_label("Size").expect("the number field");
        fixture.click(&field).settle();
        if typed {
            fixture.key(Key::A, Modifiers::COMMAND).type_text("42").advance(2.0).settle();
        }
        fixture.key(Key::ArrowUp, Modifiers::NONE).advance(2.0).settle();
        fixture.key(Key::ArrowUp, Modifiers::NONE).advance(2.0).settle();
        let stepped = if typed { 44.0 } else { 12.0 };
        assert_eq!(value.get(), Some(stepped), "typed {typed}: two steps of 1 reach the value");
        frame::take_output(fixture.ctx());
        fixture.key(Key::Z, Modifiers::COMMAND).settle();
        let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
        assert_eq!(fired, vec![undo.clone()], "typed {typed}: Cmd+Z runs the app's Undo");
        assert_eq!(value.get(), Some(stepped), "typed {typed}: Cmd+Z leaves the stepped value to the app's Undo");
    }
}

/// The host rewrites the typed text as it arrives (here to upper case). The field's history would only put back the text
/// the host has just rewritten, so Cmd+Z runs the app's Undo.
#[trial]
fn undo_after_the_host_rewrites_the_typing_runs_the_app_command() {
    let undo = CommandRef::from(EditCommands::Undo).id;
    let text = Rc::new(RefCell::new("HELLO".to_owned()));
    let held = text.clone();
    let mut fixture = Fixture::new(move |ui| {
        TextField::new("Name", Bind::bound(&mut *held.borrow_mut())).id_salt("name").show(ui);
        let upper = held.borrow().to_uppercase();
        *held.borrow_mut() = upper;
    });
    fixture.command_state(EditCommands::Undo, CommandState::new().enabled(true));
    fixture.settle();
    let field = fixture.by_label("Name").expect("the text field");
    fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text("abc").advance(2.0).settle();
    assert_eq!(*text.borrow(), "ABC", "the host rewrites the typing");
    frame::take_output(fixture.ctx());
    fixture.key(Key::Z, Modifiers::COMMAND).settle();
    let fired: Vec<String> = frame::take_output(fixture.ctx()).fired.into_iter().map(|f| f.command.id).filter(|id| *id == undo).collect();
    assert_eq!(fired, vec![undo], "Cmd+Z runs the app's Undo");
    assert_eq!(*text.borrow(), "ABC", "Cmd+Z leaves the host's text in the field");
}

/// A system menu's Select All, then its Copy, each picked before the frame's UI, select the field's text and copy it
/// in their own frames; a menu pick in the UI, though before the field, copies in the next frame. Guards against a
/// system menu edit that waited a pass, against a field whose recorded edits kept Copy disabled after a Select All of
/// the same pass (which dropped the Copy), and against an in-window menu's edit taken a frame earlier than before or
/// lost.
#[trial]
fn a_menus_select_all_then_copy_copy_the_fields_text() {
    let mut rig = rig(false);
    rig.fixture.key(Key::End, Modifiers::NONE).settle();
    rig.menu.set(Some((EditCommands::SelectAll, false)));
    rig.fixture.frame(Vec::new());
    rig.menu.set(Some((EditCommands::Copy, false)));
    rig.fixture.frame(Vec::new());
    assert_eq!(rig.fixture.copied(), ["hello"], "the system menu's Copy copies the selected text in its own frame");
    assert!(rig.focus_in_the_field(), "the field keeps the focus");

    rig.menu.set(Some((EditCommands::Copy, true)));
    rig.fixture.frame(Vec::new());
    assert!(rig.fixture.copied().is_empty(), "the in-window menu's Copy waits for the next frame");
    rig.fixture.frame(Vec::new());
    assert_eq!(rig.fixture.copied(), ["hello"], "the in-window menu's Copy copies in the next frame");
}
