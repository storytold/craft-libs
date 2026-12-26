//! `CellEdit::Pending`: a chord pressed into a row's shortcut cell waits there until it is accepted.

use craft_keymap::{CommandRef, Platform};
use craft_menu::shortcuts::{CellEdit, ConflictMode};
use craft_ui::contract::Role;
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::trial;
use egui::{Key, Modifiers};

use super::fixture::Rig;

const NOTE: &str = "a note on a free function key";
const INSTRUCTIONS: &str = "Click a shortcut and press keys";

fn rig() -> Rig {
    Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.pending_note = Some(Box::new(|_, binding| (binding.to_string() == "Shift+F8").then(|| NOTE.to_owned())));
        options.instructions = Some(INSTRUCTIONS.to_owned());
    })
}

/// Whether the button `label` can be clicked.
fn enabled(rig: &Rig, label: &str) -> bool {
    let button = rig.named(label, Role::BUTTON);
    !rig.fixture.tree().is_disabled_key(button.node)
}

/// Whether a status or alert line contains `part`.
fn says(rig: &Rig, part: &str) -> bool {
    [Role::STATUS, Role::ALERT].into_iter().any(|role| !rig.names_with(role, part).is_empty())
}

/// Opens Save's shortcut cell and presses `key` into it.
fn press_into_save(rig: &mut Rig, modifiers: Modifiers, key: Key) {
    rig.click("Save: Ctrl+S");
    rig.press(modifiers, key);
}

#[trial]
fn a_pressed_chord_waits_in_the_cell_until_enter() {
    let mut rig = rig();
    let original = rig.bindings("file.save");
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    assert_eq!(rig.bindings("file.save"), original, "the chord only fills the cell");
    assert!(rig.shared.borrow().state.is_recording(), "the cell stays open");

    rig.press(Modifiers::NONE, Key::F12);
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!(rig.bindings("file.save"), ["F12"], "the last chord pressed is committed");
    assert!(!rig.shared.borrow().state.is_recording());
}

#[trial]
fn escape_puts_the_cell_back_and_keeps_the_dialog_open() {
    let mut rig = rig();
    let original = rig.bindings("file.save");
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    rig.press(Modifiers::NONE, Key::Escape);
    assert_eq!(rig.bindings("file.save"), original);
    assert!(rig.is_open());
    assert!(!rig.shared.borrow().state.is_recording());
}

#[trial]
fn enter_and_escape_are_never_recorded() {
    for modifiers in [Modifiers::NONE, Modifiers::COMMAND, Modifiers::SHIFT] {
        for key in [Key::Enter, Key::Escape] {
            let mut rig = rig();
            let original = rig.bindings("file.save");
            press_into_save(&mut rig, modifiers, key);
            assert_eq!(rig.bindings("file.save"), original, "{modifiers:?} {key:?}");
            assert!(rig.is_open(), "{modifiers:?} {key:?}");
        }
    }
}

#[trial]
fn accept_commits_and_can_be_pressed_only_while_a_cell_is_open() {
    let mut rig = rig();
    assert!(!enabled(&rig, "Accept"), "nothing to accept with no cell open");
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    assert!(enabled(&rig, "Accept"));
    rig.click("Accept");
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(!enabled(&rig, "Accept"));
}

#[trial]
fn a_chord_in_use_is_named_and_accept_takes_it_from_its_holder() {
    let mut rig = rig();
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    assert!(says(&rig, "is used by Save"), "the warning names the holder");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "the holder keeps it while it waits");

    rig.click("Accept");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
    assert!(rig.bindings("file.save").is_empty(), "taken from Save");
}

#[trial]
fn accept_and_go_to_conflict_commits_and_selects_the_holder() {
    let mut rig = rig();
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    rig.click("Accept and Go to Conflict");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
    let shared = rig.shared.borrow();
    assert_eq!(shared.state.snapshot(&shared.km).unwrap().selected, Some(CommandRef::from("file.save")));
}

#[trial]
fn undo_changes_drops_the_waiting_chord() {
    let mut rig = rig();
    let (save, export) = (rig.bindings("file.save"), rig.bindings("file.export"));
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    rig.click("Undo Changes");
    assert_eq!(rig.bindings("file.save"), save);
    assert_eq!(rig.bindings("file.export"), export);
    assert!(!enabled(&rig, "Accept"), "the cell closed");
}

#[trial]
fn opening_another_cell_commits_the_waiting_chord() {
    let mut rig = rig();
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    rig.click("Export…: Ctrl+E");
    assert_eq!(rig.bindings("file.save"), ["F11"], "committed where it was pressed");
    assert!(rig.shared.borrow().state.is_recording(), "the other cell opened");
    rig.press(Modifiers::NONE, Key::Escape);
    assert_eq!(rig.bindings("file.export"), ["Cmd+E"]);
}

#[trial]
fn ok_commits_the_waiting_chord() {
    let mut rig = rig();
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    rig.click("OK");
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(!rig.is_open());
}

#[trial]
fn the_app_note_shows_for_a_free_chord_only_while_it_waits() {
    let mut rig = rig();
    press_into_save(&mut rig, Modifiers::NONE, Key::F8);
    assert!(!says(&rig, NOTE), "the app's rule left F8 alone");
    rig.press(Modifiers::SHIFT, Key::F8);
    assert!(says(&rig, NOTE));
    rig.click("Undo Changes");
    assert!(!says(&rig, NOTE));
}

#[trial]
fn the_instructions_show_only_while_no_cell_is_open() {
    let mut rig = rig();
    assert!(rig.has(INSTRUCTIONS));
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    assert!(!rig.has(INSTRUCTIONS));
    rig.press(Modifiers::NONE, Key::Escape);
    assert!(rig.has(INSTRUCTIONS));
}

/// A chip clicked while another cell holds that chip's chord: the commit takes the chord from the chip's command, so the
/// new recording adds a chord to it rather than replacing one that is gone (which would store nothing).
#[trial]
fn a_chip_whose_chord_the_waiting_cell_takes_records_a_new_chord() {
    let mut rig = rig();
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    rig.click("Save: Ctrl+S");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"], "the waiting chord was committed");
    assert!(rig.bindings("file.save").is_empty(), "taken from Save");
    rig.press(Modifiers::NONE, Key::F11);
    rig.press(Modifiers::NONE, Key::Enter);
    assert_eq!(rig.bindings("file.save"), ["F11"], "Save takes the recorded chord");
}

/// With conflicts kept, the warning on a chord in use says that Accept keeps it on its holder too.
#[trial]
fn with_conflicts_kept_the_warning_says_accept_keeps_both() {
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.conflicts = ConflictMode::Keep;
    });
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    assert!(says(&rig, "Accept keeps both"), "the warning matches what Accept does");
    assert!(!says(&rig, "Accept takes it from there"));
    rig.click("Accept");
    assert_eq!((rig.bindings("file.export"), rig.bindings("file.save")), (vec!["Cmd+S".to_owned()], vec!["Cmd+S".to_owned()]));
}

/// With double presses on, the last single press waits out its window; Accept, OK and leaving for another cell take
/// it, as Enter does, rather than the chord before it.
#[trial]
fn accept_ok_and_leaving_take_a_press_still_waiting_for_a_double() {
    for finish in ["Accept", "OK", "Export…: Ctrl+E"] {
        let mut rig = Rig::tuned(Platform::Windows, |options| {
            options.cell_edit = CellEdit::Pending;
            options.double_press = true;
        });
        press_into_save(&mut rig, Modifiers::NONE, Key::F12);
        rig.fixture.advance(1.0);
        rig.pass();
        rig.press(Modifiers::NONE, Key::F11);
        rig.click(finish);
        assert_eq!(rig.bindings("file.save"), ["F11"], "{finish}: the press the cell showed");
    }
}

/// Accept and Go to Conflict commits the chord its notice names, not a newer press still waiting for a double.
#[trial]
fn accept_and_go_to_conflict_commits_the_chord_it_names() {
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.double_press = true;
    });
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    rig.fixture.advance(1.0);
    rig.pass();
    assert!(says(&rig, "is used by Save"));
    rig.press(Modifiers::NONE, Key::F11);
    rig.click("Accept and Go to Conflict");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"], "the named chord is committed");
    let shared = rig.shared.borrow();
    assert_eq!(shared.state.snapshot(&shared.km).unwrap().selected, Some(CommandRef::from("file.save")), "and its holder selected");
}

/// OK keeps the dialog open to show why when the press it takes from the cell is refused.
#[trial]
fn ok_stays_open_when_the_waiting_press_is_refused() {
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.double_press = true;
        options.accept = Some(Box::new(|_, binding| if binding.to_string() == "F11" { Err("F11 is taken by the app".into()) } else { Ok(()) }));
    });
    press_into_save(&mut rig, Modifiers::NONE, Key::F12);
    rig.fixture.advance(1.0);
    rig.pass();
    rig.press(Modifiers::NONE, Key::F11);
    rig.click("OK");
    assert!(rig.is_open(), "the dialog stays open");
    assert!(says(&rig, "F11 is taken by the app"), "and says why");
}

/// Leaving a cell for another row settles the press still waiting there; when that press is refused, the next OK
/// stays open with the refusal shown, and the one after closes.
#[trial]
fn ok_after_leaving_a_cell_with_a_refused_press_stays_open_while_its_refusal_shows() {
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.double_press = true;
        options.accept = Some(Box::new(|_, binding| if binding.to_string() == "F11" { Err("F11 is taken by the app".into()) } else { Ok(()) }));
    });
    press_into_save(&mut rig, Modifiers::NONE, Key::F12);
    rig.fixture.advance(1.0);
    rig.pass();
    rig.press(Modifiers::NONE, Key::F11);
    // A press on the Export row's name, left of its shortcut chips, selects that row.
    let tree = rig.fixture.tree();
    let row =
        rig.fixture.by_role(Role::ROW).into_iter().find(|r| tree.name_of(r.node).is_some_and(|n| n.starts_with("Export"))).expect("the Export row");
    let at = egui::pos2(row.rect.left() + 8.0, row.rect.center().y);
    rig.fixture.frame(vec![moved(at), press(at)]);
    rig.fixture.frame(vec![release(at)]);
    rig.fixture.settle();
    assert!(says(&rig, "F11 is taken by the app"), "leaving the cell settled the refused press");
    rig.click("OK");
    assert!(rig.is_open(), "OK stays open while the refusal shows");
    rig.click("OK");
    assert!(!rig.is_open(), "the next OK closes");
}

/// Gives Export Save's chord, so Save is left without a key.
fn export_takes_saves_chord(rig: &mut Rig) {
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    rig.click("Accept");
    assert!(rig.bindings("file.save").is_empty(), "Export took Save's chord");
}

/// Use Default on a command whose default another command took: the default waits in the cell with the warning, as a
/// pressed chord does, and Accept moves it back. The other command keeps nothing of it, and its own default is not
/// restored.
#[trial]
fn use_default_waits_in_the_cell_and_accept_takes_the_chord_back() {
    let mut rig = rig();
    export_takes_saves_chord(&mut rig);
    rig.click("Restore the default for Save");
    assert!(says(&rig, "is used by Export"), "the warning names the command holding the default");
    assert!(rig.bindings("file.save").is_empty(), "nothing moves while it waits");
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
    rig.click("Accept");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"], "Save has its default again");
    assert!(rig.bindings("file.export").is_empty(), "taken from Export, whose own default stays away");
}

/// Undo Changes on a waiting default leaves both commands as they were.
#[trial]
fn undo_changes_drops_a_waiting_default() {
    let mut rig = rig();
    export_takes_saves_chord(&mut rig);
    rig.click("Restore the default for Save");
    rig.click("Undo Changes");
    assert!(rig.bindings("file.save").is_empty());
    assert_eq!(rig.bindings("file.export"), ["Cmd+S"]);
}

/// A default nobody holds waits too, and Accept restores it.
#[trial]
fn a_free_default_waits_for_accept() {
    let mut rig = rig();
    rig.click("Save: Ctrl+S");
    rig.press(Modifiers::NONE, Key::F11);
    rig.click("Accept");
    rig.click("Restore the default for Save");
    assert_eq!(rig.bindings("file.save"), ["F11"], "it waits");
    rig.click("Accept");
    assert_eq!(rig.bindings("file.save"), ["Cmd+S"]);
}

/// The app's stored-key rule: a tool stores Shift+J as J, and the `accept` rule sees the stored chord.
#[trial]
fn the_stored_key_rule_changes_the_chord_before_it_is_checked() {
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.stored_key = Some(Box::new(|def, mut binding| {
            if let craft_keymap::Trigger::Keys { chord, .. } = &mut binding.trigger {
                let mods = &mut chord.mods;
                if matches!(def.kind, craft_keymap::CommandKind::Tool { .. }) && mods.shift && !mods.cmd && !mods.ctrl && !mods.alt {
                    mods.shift = false;
                }
            }
            binding
        }));
        options.accept = Some(Box::new(|_, binding| if binding.to_string() == "K" { Err("the rule saw K".into()) } else { Ok(()) }));
    });
    rig.click("Marquee Tool: M");
    rig.press(Modifiers::SHIFT, Key::K);
    assert!(says(&rig, "the rule saw K"), "the accept rule reads the stored chord");
    assert_eq!(rig.bindings("tool.marquee"), ["M"]);
    rig.click("Marquee Tool: M");
    rig.press(Modifiers::SHIFT, Key::J);
    rig.click("Accept");
    assert_eq!(rig.bindings("tool.marquee"), ["J"], "Shift+J is stored as J");
    rig.click("Save: Ctrl+S");
    rig.press(Modifiers::SHIFT, Key::F11);
    rig.click("Accept");
    assert_eq!(rig.bindings("file.save"), ["Shift+F11"], "a command that is not a tool keeps the chord as pressed");
}

/// The app's conflict note goes under the conflict message of a chord other commands hold, and a rule that returns
/// nothing leaves the message as it was.
#[trial]
fn the_conflict_note_goes_under_the_conflict_message() {
    const CONFLICT_NOTE: &str = "the app's note on a key in use";
    let mut rig = Rig::tuned(Platform::Windows, |options| {
        options.cell_edit = CellEdit::Pending;
        options.conflict_note = Some(Box::new(|def, _| (def.command.id == "file.export").then(|| CONFLICT_NOTE.to_owned())));
    });
    rig.click("Export…: Ctrl+E");
    rig.press(Modifiers::COMMAND, Key::S);
    assert!(says(&rig, "is used by Save") && says(&rig, CONFLICT_NOTE), "the conflict is still named, and the note is shown");
    // The accessible name joins lines with a space, so the painted text says where the note starts: on a line of its
    // own, after the conflict message.
    let painted: Vec<String> = rig.fixture.texts().iter().map(|run| run.text.clone()).filter(|text| text.contains(CONFLICT_NOTE)).collect();
    let under = painted.iter().any(|text| {
        text.find("is used by Save").zip(text.find(CONFLICT_NOTE)).is_some_and(|(used, note)| used < note && text[used..note].contains('\n'))
    });
    assert!(under, "the note starts on a new line under the conflict message: {painted:?}");
    rig.press(Modifiers::NONE, Key::Escape);

    rig.click("Save: Ctrl+S");
    rig.press(Modifiers::COMMAND, Key::E);
    assert!(says(&rig, "is used by"), "the conflict is named");
    assert!(!says(&rig, CONFLICT_NOTE), "a rule that returns nothing adds nothing");
}

/// Where the app reads the pad's own keys, the pad's Enter still accepts the waiting chord.
#[trial]
fn the_pads_enter_commits_a_waiting_chord() {
    let mut rig = rig();
    craft_ui::runtime::keys::set_numpad_keys(rig.fixture.ctx(), craft_keymap::NumpadKeys::OwnFirst);
    press_into_save(&mut rig, Modifiers::NONE, Key::F11);
    for pressed in [true, false] {
        let physical_key = Some(Key::NumpadEnter);
        rig.fixture.frame(vec![egui::Event::Key { key: Key::Enter, physical_key, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
    rig.fixture.settle();
    assert_eq!(rig.bindings("file.save"), ["F11"]);
    assert!(!rig.shared.borrow().state.is_recording());
}
