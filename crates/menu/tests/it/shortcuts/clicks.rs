//! The Mouse column ([`ClickCells::Column`]) on the dialog host: production's mouse shortcut editing, recorded through
//! the input filter's click recording.

use std::cell::RefCell;
use std::rc::Rc;

use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, Keymap, Platform, Scope, Scopes};
use craft_menu::shortcuts::{ClickCells, ConflictMode, HostedShortcuts, Options};
use craft_ui::dialog::{DialogHost, DialogResult};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Event, Key, Modifiers, PointerButton};

fn binding(text: &str) -> Binding {
    Binding::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// Save on Ctrl+S, and two gestures on clicks, as production's viewport has them.
fn keymap() -> Keymap {
    let gesture =
        |id: &str, label: &str, click: &str| CommandDef::new(id, label, Scope::app()).with_kind(CommandKind::Gesture).with_default(binding(click));
    let catalog = vec![
        CommandDef::new("file.save", "Save project", Scope::app()).with_default(binding("Ctrl+S")),
        gesture("mouse.line", "Paint a straight line", "Shift+LMB"),
        gesture("mouse.stencil.snap", "Snap stencil rotation", "Shift+S+LMB"),
    ];
    Keymap::new(catalog, Scopes::new(), Platform::Windows)
}

/// The dialog with the Mouse column on a host shown each pass; a recorded click takes its click from other commands, as
/// production's editor did.
fn open() -> (Rc<RefCell<DialogHost>>, Fixture) {
    open_with(Options::default())
}

/// [`open`] with `options` besides the Mouse column and Steal.
fn open_with(mut options: Options) -> (Rc<RefCell<DialogHost>>, Fixture) {
    options.clicks = ClickCells::Column;
    options.conflicts = ConflictMode::Steal;
    let host = Rc::new(RefCell::new(DialogHost::new()));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(egui::vec2(1000.0, 700.0));
    host.borrow_mut().open(HostedShortcuts::new(keymap()).options(options).automation_key("shortcuts"));
    fixture.settle();
    (host, fixture)
}

fn target(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| panic!("{label} is on screen"))
}

/// `button` pressed and released over `at` with `modifiers`, a frame each.
fn button(fixture: &mut Fixture, at: &Target, button: PointerButton, modifiers: Modifiers) {
    let pos = at.center();
    fixture.frame(vec![pointer::moved(pos)]);
    for pressed in [true, false] {
        fixture.frame(vec![Event::PointerButton { pos, button, pressed, modifiers }]);
    }
    fixture.settle();
}

/// The bindings of `command` in the open dialog's keymap.
fn bindings(host: &RefCell<DialogHost>, command: &str) -> Vec<Binding> {
    host.borrow().get::<HostedShortcuts>().map(|dialog| dialog.keymap().bindings(&CommandRef::new(command))).unwrap_or_default()
}

/// Production's `keyboard_and_mouse_alternatives_can_be_edited_separately`: a Shift-click recorded over OK becomes
/// Save's mouse alternate beside its key and does not press OK; the gesture that held the click gives it up and takes it
/// back when restored; a mouse alternate is removed with Delete while recording over it, and OK keeps the key alone.
#[trial]
fn keyboard_and_mouse_alternatives_can_be_edited_separately() {
    let (host, mut fixture) = open();
    let add = target(&fixture, "Add a mouse shortcut to Save project");
    fixture.click(&add).settle();
    let ok = target(&fixture, "OK");
    button(&mut fixture, &ok, PointerButton::Primary, Modifiers::SHIFT);
    assert!(host.borrow().get::<HostedShortcuts>().is_some(), "recording over OK must not click through");
    assert_eq!(bindings(&host, "file.save"), [binding("Ctrl+S"), binding("Shift+LMB")]);
    assert!(bindings(&host, "mouse.line").is_empty(), "the new action owns this shortcut");

    let reset = target(&fixture, "Restore the default for Paint a straight line");
    fixture.click(&reset).settle();
    assert_eq!(bindings(&host, "file.save"), [binding("Ctrl+S")]);
    assert_eq!(bindings(&host, "mouse.line"), [binding("Shift+LMB")]);

    let add = target(&fixture, "Add a mouse shortcut to Save project");
    fixture.click(&add).settle();
    let ok = target(&fixture, "OK");
    button(&mut fixture, &ok, PointerButton::Primary, Modifiers::SHIFT);
    let alternate = target(&fixture, "Save project: Shift + LMB");
    fixture.click(&alternate).settle();
    fixture.key(Key::Delete, Modifiers::NONE).settle();
    assert_eq!(bindings(&host, "file.save"), [binding("Ctrl+S")]);

    let ok = target(&fixture, "OK");
    fixture.click(&ok).settle();
    let answer = host.borrow_mut().take::<HostedShortcuts>();
    let Some(DialogResult::Ok(answer)) = answer else { panic!("OK answers: {answer:?}") };
    assert_eq!(answer.keymap.bindings(&CommandRef::new("file.save")), [binding("Ctrl+S")]);
}

/// Production's `the_mouse_recorder_waits_for_a_button_and_rejects_a_fourth_input`: with K held, Alt+Shift with the
/// middle button is four inputs, refused with "Up to 3 inputs" and nothing changed; Shift with the middle button records
/// Shift+K+MMB over the gesture's click.
#[trial]
fn the_mouse_recorder_waits_for_a_button_and_rejects_a_fourth_input() {
    let (host, mut fixture) = open();
    let chip = target(&fixture, "Snap stencil rotation: Shift + S + LMB");
    fixture.click(&chip).settle();
    fixture.frame(vec![key_press(Key::K, Modifiers::SHIFT)]);
    fixture.settle();
    let ok = target(&fixture, "OK");
    button(&mut fixture, &ok, PointerButton::Middle, Modifiers::ALT | Modifiers::SHIFT);
    // The refusal is the recording field's text, its value; the field is named for the row.
    let field = target(&fixture, "Snap stencil rotation: press a mouse button");
    assert_eq!(fixture.tree().value_of(field.node), Some("Up to 3 inputs"), "the cell says why the press was refused");
    assert!(host.borrow().get::<HostedShortcuts>().is_some_and(|dialog| dialog.keymap().overrides().is_empty()), "nothing changed");
    button(&mut fixture, &ok, PointerButton::Middle, Modifiers::SHIFT);
    assert_eq!(bindings(&host, "mouse.stencil.snap"), [binding("Shift+K+MMB")]);
}

/// Guards `Options::bindings_per_command` being read: a command that reaches the app's cap offers no further add
/// button in any column, where the keymap's own limit would still leave room.
#[trial]
fn a_command_at_the_apps_binding_cap_offers_no_add_button() {
    let (host, mut fixture) = open_with(Options::default().with(|o| o.bindings_per_command = 2));
    assert!(fixture.by_label("Add a shortcut to Save project").is_some(), "one binding is under the cap");
    let add = target(&fixture, "Add a mouse shortcut to Save project");
    fixture.click(&add).settle();
    let ok = target(&fixture, "OK");
    button(&mut fixture, &ok, PointerButton::Primary, Modifiers::SHIFT);
    assert_eq!(bindings(&host, "file.save").len(), 2, "the recorded click is added");
    assert!(fixture.by_label("Add a shortcut to Save project").is_none(), "a full row offers no key add button");
    assert!(fixture.by_label("Add a mouse shortcut to Save project").is_none(), "a full row offers no click add button");
}
