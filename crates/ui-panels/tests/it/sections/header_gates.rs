//! A header's own activations: its icon commands, and the end switch of a gate that is not the lead. Each is a part of
//! one title row, so a press on one must reach that part alone.

use craft_behavior::{PartKey, PartRef};
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _};
use craft_ui::runtime::commands::{CommandState, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::sections::{GateLook, HeaderCommand, Section, TitleRow};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::{key_press, key_repeat};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers};
use std::cell::Cell;
use std::rc::Rc;

/// The part a title row's command at `at` is, in reading order.
fn command(at: u64) -> PartRef {
    PartKey::new("command").at(at)
}

/// The part of the row that holds focus.
fn focused_part(fixture: &Fixture) -> Option<PartRef> {
    fixture.focused_stop().and_then(|(_, part)| part)
}

#[trial]
fn a_header_command_fires_on_click_and_enter_without_folding_and_is_no_tab_stop_while_disabled() {
    let open = Rc::new(Cell::new(true));
    let row = Rc::new(Cell::new(None));
    let (shown, seen_row) = (Rc::clone(&open), Rc::clone(&row));
    let mut fixture = Fixture::new(move |ui| {
        let mut now = shown.get();
        let out = TitleRow::new("Brush")
            .disclosure(Bind::bound(&mut now))
            .commands([
                HeaderCommand::new(craft_behavior::IconId::new("undo"), EditCommands::Undo),
                HeaderCommand::new(craft_behavior::IconId::new("redo"), EditCommands::Redo),
            ])
            .show(ui);
        seen_row.set(Some(out.edit.response.id));
        shown.set(now);
    });
    fixture.command_state(EditCommands::Redo, CommandState::new().enabled(false));
    fixture.settle();
    let _ = take_output(fixture.ctx());

    let row = row.get().expect("the row ran");
    let first = fixture.part(row, command(0)).expect("the first command shows");
    fixture.click(&first);
    fixture.idle(2);
    assert_eq!(take_output(fixture.ctx()).fired.len(), 1, "a click on the command fires it");
    assert!(open.get(), "a click on a command leaves the disclosure unfolded");

    // Reach the command by keyboard: Tab enters the row's group, the arrows move inside it.
    for _ in 0..4 {
        if fixture.focused_stop().is_some() {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE);
        fixture.idle(1);
    }
    for _ in 0..4 {
        if focused_part(&fixture) == Some(command(0)) {
            break;
        }
        fixture.key(Key::ArrowRight, Modifiers::NONE);
        fixture.idle(1);
    }
    assert_eq!(focused_part(&fixture), Some(command(0)), "the keyboard reaches the enabled command");
    let _ = take_output(fixture.ctx());
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.idle(2);
    assert_eq!(take_output(fixture.ctx()).fired.len(), 1, "Enter on the command fires it");
    assert!(open.get(), "Enter on a command leaves the disclosure unfolded");

    // From the enabled command, neither the arrows nor Tab land on the disabled one after it.
    let mut reached = Vec::new();
    for key in [Key::ArrowRight, Key::ArrowRight, Key::Tab, Key::Tab] {
        fixture.key(key, Modifiers::NONE);
        fixture.idle(1);
        reached.push(focused_part(&fixture));
    }
    assert!(!reached.contains(&Some(command(1))), "a disabled command is no stop: {reached:?}");
}

/// Enter held on a section's disclosure folds it, and held on its gate's switch turns the gate off, once: the repeats
/// do not flip either back.
#[trial]
fn a_held_enter_flips_the_disclosure_and_the_gate_switch_once() {
    for (part, flipped) in [("lead", (false, true)), ("gate", (true, false))] {
        for marked in [true, false] {
            let state = Rc::new(Cell::new((true, true)));
            let shown = Rc::clone(&state);
            let mut fixture = Fixture::new(move |ui| {
                let (mut open, mut gate) = shown.get();
                let _ =
                    TitleRow::new("Symmetry").disclosure(Bind::bound(&mut open)).gate(Bind::bound(&mut gate)).gate_look(GateLook::Switch).show(ui);
                shown.set((open, gate));
            });
            fixture.settle();
            let part = PartRef::from(PartKey::new(part));
            for key in [Key::Tab, Key::ArrowRight, Key::ArrowRight, Key::ArrowRight] {
                if focused_part(&fixture) == Some(part) {
                    break;
                }
                fixture.key(key, Modifiers::NONE).idle(2);
            }
            assert_eq!(focused_part(&fixture), Some(part), "the keyboard reaches the part");
            let enter = || key_press(Key::Enter, Modifiers::NONE);
            let repeat = if marked { key_repeat(Key::Enter, Modifiers::NONE) } else { enter() };
            fixture.frame(vec![enter()]);
            assert_eq!(state.get(), flipped, "{part:?} flips at the press");
            fixture.frame(vec![repeat.clone()]).idle(1);
            assert_eq!(state.get(), flipped, "{part:?} leaves a repeat out, marked: {marked}");
            fixture.frame(vec![repeat.clone(), repeat.clone()]).frame(vec![repeat]).idle(1);
            assert_eq!(state.get(), flipped, "{part:?} leaves the later repeats out, marked: {marked}");
            fixture.frame(vec![key_release(Key::Enter, Modifiers::NONE)]);
            fixture.key(Key::Enter, Modifiers::NONE).idle(2);
            assert_eq!(state.get(), (true, true), "{part:?} flips back at the next press");
        }
    }
}

#[trial]
fn a_switch_gate_flips_only_by_its_switch_and_a_title_click_still_folds() {
    let state = Rc::new(Cell::new((true, true)));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let (mut open, mut gate) = shown.get();
        Section::new("Symmetry").open(Bind::bound(&mut open)).gate(Bind::bound(&mut gate)).gate_look(GateLook::Switch).show(ui, |ui, _| {
            ui.label("body");
        });
        shown.set((open, gate));
    });
    fixture.settle();

    let switch = fixture.by_role(Role::SWITCH).into_iter().next().expect("the gate shows as a switch");
    fixture.click(&switch);
    fixture.idle(2);
    assert_eq!(state.get(), (true, false), "a press on the switch flips the gate and leaves the section open");

    let title = fixture.texts().iter().find(|run| run.text == "Symmetry").map(|run| run.rect).expect("the title is painted");
    assert!(!title.intersects(switch.rect), "the title band and the switch are apart");
    fixture.click_at(title.center());
    fixture.idle(2);
    assert_eq!(state.get(), (false, false), "a click on the title folds the section and leaves the gate");
}
