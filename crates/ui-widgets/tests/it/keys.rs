//! Which key roles take Delete: a command scope gets Delete from a focused button, while a deletable list and a text
//! field keep it, and a collection that leaves its arrows to its owner lets the owner's arrow command run.

use craft_ui::contract::{Bind, CommandSet, Commands as _, Show as _, ShowContainer as _};
use craft_ui::popover::Popover;
use craft_ui::runtime::commands::CommandScope;
use craft_ui::runtime::focus::Initial;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The commands of the scope: Delete and a bare Down, both kept from the window's shortcuts while focus is inside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "keysTrial", scope = "trial.keys")]
#[non_exhaustive]
enum KeysCommand {
    #[command(label = "Remove", default = "Delete", modal = "always")]
    Remove,
    #[command(label = "Step", default = "Down", modal = "always")]
    Step,
}

const SCOPE: CommandScope = <KeysCommand as CommandSet>::SCOPE;

/// How often each command of the scope ran.
#[derive(Default)]
struct Ran {
    remove: Cell<u32>,
    step: Cell<u32>,
}

/// Counts the scope's commands that `$cx` has this pass.
macro_rules! count {
    ($cx:expr, $ran:expr) => {
        while let Some((command, _)) = $cx.take_command::<KeysCommand>() {
            let counter = if command == KeysCommand::Remove { &$ran.remove } else { &$ran.step };
            counter.set(counter.get() + 1);
        }
    };
}

/// Backspace and Delete in a text field edit its text, and the scope's Delete command does not run.
#[trial]
fn backspace_and_delete_in_a_text_field_edit_the_text() {
    let ran = Rc::new(Ran::default());
    let text = Rc::new(RefCell::new(String::new()));
    let (seen, shown) = (ran.clone(), text.clone());
    let mut fixture = Fixture::new(move |ui| {
        Popover::new("Card", Bind::given(true)).initial_focus(Initial::First).command_scope(SCOPE).show(ui, |ui, cx| {
            count!(cx, seen);
            TextField::new("Name", Bind::bound(&mut *shown.borrow_mut())).show(ui);
        });
    });
    fixture.settle();
    fixture.type_text("abc");
    fixture.idle(2);
    fixture.key(Key::Backspace, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(*text.borrow(), "ab");
    fixture.key(Key::Home, Modifiers::NONE);
    fixture.key(Key::Delete, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(*text.borrow(), "b");
    assert_eq!(ran.remove.get(), 0);
}

use craft_ui::choice::{Radio, RadioGroup};
use craft_ui::contract::Props as _;

/// Enter on a focused radio does not select it (it belongs to the dialog's default button); Space selects.
#[trial]
fn enter_on_a_focused_radio_does_not_select_it_but_space_does() {
    let value = Rc::new(Cell::new(0_u8));
    let held = Rc::clone(&value);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.get();
        RadioGroup::new("Units", Bind::bound(&mut current)).show(ui, |ui, _| {
            Radio::new(1_u8).label("Pixels").show(ui);
            Radio::new(2_u8).label("Points").show(ui);
        });
        held.set(current);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(value.get(), 0, "Enter leaves the radio unselected for the dialog default");
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(value.get(), 1, "Space selects the focused radio");
}

use craft_ui::choice::Checkbox;

/// Enter on a focused check box does not toggle it (it belongs to the dialog's default button); Space toggles.
#[trial]
fn enter_on_a_focused_checkbox_does_not_toggle_it_but_space_does() {
    let on = Rc::new(Cell::new(false));
    let held = Rc::clone(&on);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = held.get();
        Checkbox::new(Bind::bound(&mut current)).label("Convert to Process").show(ui);
        held.set(current);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert!(!on.get(), "Enter leaves the check box for the dialog default");
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(2);
    assert!(on.get(), "Space toggles the focused check box");
}

use craft_ui::choice::Switch;

/// Enter on a focused switch does not toggle it (it belongs to the dialog's default button); Space toggles.
#[trial]
fn enter_on_a_focused_switch_does_not_toggle_it() {
    let on = Rc::new(RefCell::new(false));
    let shown = on.clone();
    let mut fixture = Fixture::new(move |ui| {
        Switch::new(Bind::bound(&mut *shown.borrow_mut())).label("Wi-Fi").show(ui);
    });
    fixture.settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    fixture.idle(2);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert!(!*on.borrow(), "Enter leaves the switch for the dialog default");
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(2);
    assert!(*on.borrow(), "Space toggles the focused switch");
    fixture.key(Key::Space, Modifiers::NONE);
    fixture.idle(2);
    assert!(!*on.borrow(), "Space toggles the focused switch back");
}
