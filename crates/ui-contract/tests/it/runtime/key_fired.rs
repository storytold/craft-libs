//! `commands::take_leading_key_fired`: a host that runs a pass's key-fired app commands in that pass takes them from the
//! front of the frame output, up to the first command it leaves there, so the commands run in the order they fired.
//! `commands::take_key_fired`, which an editor uses to run shortcuts between the inputs typed around them, still takes
//! every key-fired command of the pass.

use craft_ui::runtime::commands::{
    AppCatalog, Binding, CommandDef, CommandInput, CommandRef, FireSource, Fired, Platform, QuitCommand, Scope, ToolWindowCommand, fire,
    take_key_fired, take_leading_key_fired,
};
use craft_ui::runtime::frame;
use craft_ui::testing::{Fixture, trial};
use egui::{Context, Event, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const BOLD: &str = "keyFiredTrial.bold";
const CLOSE: &str = "keyFiredTrial.close";

/// The ids of two takes in one pass, the second right after the first.
type Takes = (Vec<String>, Vec<String>);

/// A settled fixture with Bold on Cmd+B and Close on Cmd+W, whose UI calls `take` twice in each pass and then fires
/// the command `menu` holds, once, as a menu row would.
struct Trial {
    fixture: Fixture,
    /// The passes where either take returned a command.
    takes: Rc<RefCell<Vec<Takes>>>,
    menu: Rc<Cell<Option<&'static str>>>,
}

fn ids(fired: Vec<Fired>) -> Vec<String> {
    fired.into_iter().map(|fired| fired.command.id).collect()
}

fn press(key: Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
}

fn cmd(key: Key) -> Event {
    press(key, Modifiers::COMMAND)
}

fn trial(take: fn(&Context) -> Vec<Fired>) -> Trial {
    let takes: Rc<RefCell<Vec<Takes>>> = Rc::default();
    let menu: Rc<Cell<Option<&'static str>>> = Rc::default();
    let (log, fires) = (Rc::clone(&takes), Rc::clone(&menu));
    let mut fixture = Fixture::new(move |ui| {
        let first = ids(take(ui.ctx()));
        let second = ids(take(ui.ctx()));
        if !first.is_empty() || !second.is_empty() {
            log.borrow_mut().push((first, second));
        }
        if let Some(id) = fires.take() {
            assert!(fire(ui.ctx(), CommandRef::new(id), FireSource::Menu), "{id} is enabled");
        }
    });
    fixture.os(Platform::Linux);
    let def = |id: &str, chord: &str| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("valid chord"));
    let catalog = AppCatalog::new(vec![def(BOLD, "Cmd+B"), def(CLOSE, "Cmd+W")], 1).expect("valid catalog");
    fixture.commands(CommandInput::new().catalog(catalog));
    fixture.settle();
    frame::take_output(fixture.ctx());
    takes.borrow_mut().clear();
    Trial { fixture, takes, menu }
}

/// Commands that keys fired in a row in one pass are taken together, in the order they fired, and recorded as
/// delivered.
#[trial]
fn leading_key_fired_commands_are_taken_in_the_order_they_fired() {
    let mut t = trial(take_leading_key_fired);
    t.fixture.frame(vec![cmd(Key::B), cmd(Key::W)]);
    assert_eq!(*t.takes.borrow(), vec![(vec![BOLD.to_owned(), CLOSE.to_owned()], Vec::new())]);
    let output = frame::take_output(t.fixture.ctx());
    assert!(output.fired.is_empty(), "nothing is left to the frame output: {:?}", ids(output.fired));
    assert_eq!(ids(output.delivered), vec![BOLD.to_owned(), CLOSE.to_owned()]);
}

/// A command the frame output acts on (Quit, Next Tool Window) between two key-fired commands stops the leading take
/// at it: the command fired before it is taken, and it and the command fired after it stay in the frame output in the
/// order they fired, also when the take is called again in the same pass.
#[trial]
fn a_command_left_to_the_frame_output_stops_the_leading_take_at_it() {
    let quit = CommandRef::from(QuitCommand::Quit).id;
    let next_window = CommandRef::from(ToolWindowCommand::NextToolWindow).id;
    for (barrier, id) in [(cmd(Key::Q), quit), (press(Key::F6, Modifiers::CTRL), next_window)] {
        let mut t = trial(take_leading_key_fired);
        t.fixture.frame(vec![cmd(Key::B), barrier, cmd(Key::W)]);
        assert_eq!(*t.takes.borrow(), vec![(vec![BOLD.to_owned()], Vec::new())], "only the command before {id} is taken");
        let output = frame::take_output(t.fixture.ctx());
        assert_eq!(ids(output.fired), vec![id.clone(), CLOSE.to_owned()], "{id} and Close stay, in order");
        assert_eq!(ids(output.delivered), vec![BOLD.to_owned()]);
    }
}

/// A command a menu row fired in an earlier frame, still pending, comes before the keys of this pass: the leading take
/// takes none of them, and they stay pending after it.
#[trial]
fn a_pending_menu_command_from_an_earlier_pass_stops_the_leading_take() {
    let mut t = trial(take_leading_key_fired);
    t.menu.set(Some(CLOSE));
    t.fixture.frame(Vec::new());
    t.fixture.frame(vec![cmd(Key::B)]);
    assert!(t.takes.borrow().is_empty(), "nothing is taken: {:?}", t.takes.borrow());
    let output = frame::take_output(t.fixture.ctx());
    assert_eq!(ids(output.fired), vec![CLOSE.to_owned(), BOLD.to_owned()], "the menu's Close and then Bold stay, in order");
    assert!(output.delivered.is_empty());
}

/// The take an editor interleaves with its inputs takes every key-fired command of the pass, the ones after Quit and
/// after a pending menu command too.
#[trial]
fn take_key_fired_takes_the_key_fired_commands_after_a_command_left_to_the_frame_output() {
    let mut t = trial(take_key_fired);
    t.fixture.frame(vec![cmd(Key::B), cmd(Key::Q), cmd(Key::W)]);
    assert_eq!(*t.takes.borrow(), vec![(vec![BOLD.to_owned(), CLOSE.to_owned()], Vec::new())]);
    let output = frame::take_output(t.fixture.ctx());
    assert_eq!(ids(output.fired), vec![CommandRef::from(QuitCommand::Quit).id]);
    assert_eq!(ids(output.delivered), vec![BOLD.to_owned(), CLOSE.to_owned()]);

    let mut t = trial(take_key_fired);
    t.menu.set(Some(CLOSE));
    t.fixture.frame(Vec::new());
    t.fixture.frame(vec![cmd(Key::B)]);
    assert_eq!(*t.takes.borrow(), vec![(vec![BOLD.to_owned()], Vec::new())]);
    assert_eq!(ids(frame::take_output(t.fixture.ctx()).fired), vec![CLOSE.to_owned()]);
}
