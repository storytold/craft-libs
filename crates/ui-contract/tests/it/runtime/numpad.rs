//! The number pad's keys: as the key they type until an app asks for keys of their own, then bound and recorded apart,
//! while widgets go on reading the typed key.

use super::chord_fallthrough::{PANEL, Scoped};
use craft_behavior::{Input, KeyRole};
use craft_keymap::{Chord, Key as ChordKey, NumpadKeys};
use craft_ui::contract::{Common, ContainerProps, Props as _, Show as _, ShowContainer as _};
use craft_ui::runtime::commands::{AppCatalog, Binding, CommandDef, CommandInput, Scope};
use craft_ui::runtime::focus::{FocusTarget, KeyUse, request};
use craft_ui::runtime::frame::take_output;
use craft_ui::runtime::keys::set_numpad_keys;
use craft_ui::testing::focus::{Stop, intents_of, named_id, register_stop, widget};
use craft_ui::testing::input::text;
use craft_ui::testing::{Frames, trial};
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Event, Key, Modifiers, Ui};
use std::cell::RefCell;

const MODES: [NumpadKeys; 2] = [NumpadKeys::AsTyped, NumpadKeys::OwnFirst];

/// One event of a press of the pad key `pad` that types `key`.
fn pad(key: Key, pad: Key, pressed: bool) -> Event {
    Event::Key { key, physical_key: Some(pad), pressed, repeat: false, modifiers: Modifiers::NONE }
}

/// Frames of an app that reads pad keys as `mode`, with `row` bound to 1 and `own` to the pad's 1.
fn frames(mode: NumpadKeys) -> Frames {
    let command = |id: &str, chord: &str| CommandDef::new(id, id, Scope::app()).with_default(Binding::parse(chord).expect("the chord parses"));
    let catalog = AppCatalog::new(vec![command("padTrial.row", "1"), command("padTrial.own", "Numpad1")], 1).expect("the catalog is valid");
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    set_numpad_keys(&frames.ctx, mode);
    frames
}

/// The commands one press and release of `key` at `physical` fires.
fn fired(frames: &mut Frames, show: &mut impl FnMut(&mut Ui), key: Key, physical: Key) -> Vec<String> {
    take_output(&frames.ctx);
    frames.frame(vec![pad(key, physical, true)], &mut *show);
    frames.frame(vec![pad(key, physical, false)], &mut *show);
    take_output(&frames.ctx).fired.into_iter().map(|fired| fired.command.id).collect()
}

#[trial]
fn a_pad_key_runs_its_own_command_only_where_the_app_asks() {
    for (mode, command) in MODES.into_iter().zip(["padTrial.row", "padTrial.own"]) {
        let mut frames = frames(mode);
        let mut show = |_: &mut Ui| {};
        frames.idle(2, &mut show);
        assert_eq!(fired(&mut frames, &mut show, Key::Num1, Key::Numpad1), [command], "{mode:?}");
        assert_eq!(fired(&mut frames, &mut show, Key::Num1, Key::Num1), ["padTrial.row"], "{mode:?}: the number row");
    }
}

#[trial]
fn a_recorder_takes_the_pads_own_key_only_where_the_app_asks() {
    let presses = [(Key::Num1, Key::Numpad1), (Key::Enter, Key::NumpadEnter), (Key::NumpadMultiply, Key::NumpadMultiply)];
    let typed = [ChordKey::Num1, ChordKey::Enter].map(Chord::plain).to_vec();
    let own = [ChordKey::Numpad1, ChordKey::NumpadEnter, ChordKey::NumpadMultiply].map(Chord::plain).to_vec();
    for (mode, expected) in MODES.into_iter().zip([typed, own]) {
        let recorder = named_id("pad_recorder");
        let recorded = RefCell::new(Vec::new());
        let mut show = |ui: &mut Ui| {
            widget(ui, recorder);
            register_stop(ui.ctx(), Stop::new(recorder, KeyUse::RECORDER));
            recorded.borrow_mut().extend(intents_of(ui.ctx(), Some(recorder), false).take_chords());
        };
        let mut frames = frames(mode);
        frames.idle(2, &mut show);
        request(&frames.ctx, FocusTarget::Id(recorder));
        frames.idle(2, &mut show);
        for (key, physical) in presses {
            fired(&mut frames, &mut show, key, physical);
        }
        assert_eq!(*recorded.borrow(), expected, "{mode:?}");
    }
}

#[trial]
fn a_pad_digit_stays_a_focused_text_stops_typing_and_runs_nothing() {
    for mode in MODES {
        let field = named_id("pad_field");
        let typed = RefCell::new(String::new());
        let mut show = |ui: &mut Ui| {
            widget(ui, field);
            register_stop(ui.ctx(), Stop::new(field, KeyUse::of(Input::Text)).text());
            ui.input(|input| {
                typed.borrow_mut().extend(input.events.iter().filter_map(|event| match event {
                    Event::Text(text) => Some(text.as_str()),
                    _ => None,
                }))
            });
        };
        let mut frames = frames(mode);
        frames.idle(2, &mut show);
        request(&frames.ctx, FocusTarget::Id(field));
        frames.idle(2, &mut show);
        take_output(&frames.ctx);
        frames.frame(vec![pad(Key::Num1, Key::Numpad1, true), text("1")], &mut show);
        frames.frame(vec![pad(Key::Num1, Key::Numpad1, false)], &mut show);
        assert!(take_output(&frames.ctx).fired.is_empty(), "{mode:?}");
        assert_eq!(*typed.borrow(), "1", "{mode:?}");
    }
}

/// Whether `chord`, bound in a panel's scope and nowhere else, runs when `event` is pressed on a focused control of
/// that panel with `keys` and `role`.
fn runs_in_panel(keys: KeyUse, role: KeyRole, chord: &str, event: Event) -> bool {
    let scope = PANEL.scope().expect("the scope name is valid");
    let binding = Binding::parse(chord).expect("the chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new("padTrial.panel", "Panel", scope).with_default(binding)], 1).expect("the catalog is valid");
    let seen = RefCell::new(Seen::default());
    let mut show = |ui: &mut Ui| {
        Scoped { common: Common::new(), props: ContainerProps::new().command_scope(PANEL) }.id_salt("pad panel").show(ui, |ui, _| {
            // The probe brings the panel's command chain. A stop registered ahead of its own, under its id, gives it the
            // keys and the role under test.
            let id = seen.borrow().id;
            if let Some(control) = id {
                register_stop(ui.ctx(), Stop::new(control, keys).role(role));
            }
            Probe::new(&seen).show(ui);
        });
    };
    let mut frames = Frames::new();
    frames.commands(CommandInput::new().catalog(catalog));
    set_numpad_keys(&frames.ctx, NumpadKeys::OwnFirst);
    frames.idle(4, &mut show);
    let control = seen.borrow().id.expect("the probe showed");
    request(&frames.ctx, FocusTarget::Id(control));
    frames.idle(2, &mut show);
    assert_eq!(frames.ctx.memory(|memory| memory.focused()), Some(control), "the probe has the focus");
    take_output(&frames.ctx);
    frames.frame(vec![event], &mut show);
    frames.idle(1, &mut show);
    !take_output(&frames.ctx).fired.is_empty()
}

/// The pad's Enter is a key of its own to a panel's binding wherever the main Enter is: on a control that takes no
/// Enter, and with the modifiers a control that does take Enter leaves to commands.
#[trial]
fn a_panels_binding_of_the_pads_enter_runs_where_one_of_enter_does() {
    let button = KeyUse::of(Input::Pointer);
    let mut list_role = KeyRole::new();
    list_role.space = true;
    let cases = [
        (KeyUse::CANVAS, KeyRole::new(), "", Modifiers::NONE),
        (KeyUse::CANVAS, KeyRole::new(), "Shift+", Modifiers::SHIFT),
        (KeyUse::CANVAS, KeyRole::new(), "Alt+", Modifiers::ALT),
        (button, KeyRole::new(), "Alt+", Modifiers::ALT),
        (button, list_role, "Cmd+", Modifiers::COMMAND),
    ];
    for (keys, role, prefix, modifiers) in cases {
        let press = |physical_key| Event::Key { key: Key::Enter, physical_key: Some(physical_key), pressed: true, repeat: false, modifiers };
        assert!(runs_in_panel(keys, role, &format!("{prefix}Enter"), press(Key::Enter)), "{prefix}Enter on {keys:?}");
        assert!(runs_in_panel(keys, role, &format!("{prefix}NumpadEnter"), press(Key::NumpadEnter)), "{prefix}NumpadEnter on {keys:?}");
    }
}
