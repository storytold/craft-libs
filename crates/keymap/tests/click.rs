//! Integration tests of craft-keymap: pointer-button bindings.

use craft_keymap::{
    Active, AssignError, Binding, Button, Click, ClickRecorded, CommandDef, CommandKind, CommandRef, Key, Keymap, Layout, Lookup, Mods, Overrides,
    Platform, Policy, Recorder, Scope, Scopes, Trigger,
};

fn b(text: &str) -> Binding {
    Binding::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

fn keymap(overrides: Overrides) -> Keymap {
    let catalog = vec![
        CommandDef::new("file.save", "Save project", Scope::app()).with_default(b("Ctrl+S")),
        CommandDef::new("edit.copy", "Copy", Scope::app()).with_default(b("Ctrl+C")).with_default(b("Ctrl+C Ctrl+C")),
        CommandDef::new("tool.brush", "Brush", Scope::app()).with_default(b("Hold B")),
        CommandDef::new("mouse.line", "Paint a straight line", Scope::app()).with_kind(CommandKind::Gesture).with_default(b("Shift+LMB")),
    ];
    let mut km = Keymap::new(catalog, Scopes::new(), Platform::Windows).with_overrides(overrides);
    km.set_holds(true);
    km
}

#[test]
fn a_click_with_a_held_key_round_trips_through_text_and_settings() {
    for &button in Button::ALL {
        for key in [None, Some(Key::K), Some(Key::Plus)] {
            for bits in 0..16u8 {
                let mods = Mods { cmd: bits & 1 != 0, ctrl: bits & 2 != 0, alt: bits & 4 != 0, shift: bits & 8 != 0 };
                let click = Click { mods, key, button };
                let trigger = Trigger::click(click);
                let text = trigger.to_string();
                assert_eq!(Trigger::parse(&text), Ok(trigger), "{text}");
                let json = serde_json::to_string(&trigger).unwrap();
                assert_eq!(serde_json::from_str::<Trigger>(&json).unwrap(), trigger, "{json}");
            }
        }
    }
    // The text production's settings stored for a stencil gesture.
    let stored = Trigger::parse("Shift+K+MMB").unwrap();
    assert_eq!(stored.as_click(), Some(Click::new(Mods::SHIFT, Button::Middle).with_key(Key::K)));
    assert!(stored.chord().is_none(), "a click is no key chord");
    assert!(Trigger::parse("Shift+K+J+MMB").is_err(), "a click holds at most one key");
}

#[test]
fn a_keymap_stored_before_clicks_existed_reads_the_same() {
    let stored = r#"[{"command":"file.save","keys":["Ctrl+Alt+S","Shift+F12"]},{"command":"edit.copy","keys":["Ctrl+Insert Ctrl+Insert"]},{"command":"tool.brush","keys":["Hold N"]}]"#;
    let km = keymap(serde_json::from_str(stored).unwrap());
    assert!(km.problems().is_empty(), "{:?}", km.problems());
    assert_eq!(km.bindings(&"file.save".into()), [b("Ctrl+Alt+S"), b("Shift+F12")]);
    assert!(km.bindings(&"edit.copy".into())[0].trigger.is_double());
    assert!(km.bindings(&"tool.brush".into())[0].trigger.is_hold());
    // Keys and clicks side by side in one command's entry, as the shortcut editor writes them.
    let mixed = r#"{"file.save":["Ctrl+S","Shift+LMB"]}"#;
    let km = keymap(serde_json::from_str(mixed).unwrap());
    assert!(km.problems().is_empty(), "{:?}", km.problems());
    let saved = km.bindings(&"file.save".into());
    assert!(saved[0].trigger.chord().is_some() && saved[1].trigger.is_click(), "{saved:?}");
    let written = serde_json::to_string(&km.overrides()).unwrap();
    assert_eq!(serde_json::from_str::<Overrides>(&written).unwrap(), *km.overrides(), "{written}");
}

#[test]
fn a_click_runs_the_command_that_binds_it_and_clashes_like_a_key() {
    let mut km = keymap(Overrides::new());
    let layout = Layout::new();
    let shift_click = Click::new(Mods::SHIFT, Button::Primary);
    let save = CommandRef::new("file.save");
    assert_eq!(km.lookup_click(&layout, shift_click, &Active::NONE), Lookup::Run("mouse.line".into()));
    // Taking the gesture's click for Save asks first, as for a key another command holds.
    let refused = km.assign(&save, Binding::new(shift_click), Policy::Refuse);
    assert!(matches!(refused, Err(AssignError::Taken(_))), "{refused:?}");
    km.assign(&save, Binding::new(shift_click), Policy::Steal).unwrap();
    assert_eq!(km.lookup_click(&layout, shift_click, &Active::NONE), Lookup::Run(save.clone()));
    assert!(km.bindings(&"mouse.line".into()).is_empty(), "the gesture gave its click up");
    // A key held with the click makes another click; a key press never runs a click binding.
    assert_eq!(km.lookup_click(&layout, shift_click.with_key(Key::K), &Active::NONE), Lookup::None);
    assert_eq!(km.lookup(&craft_keymap::Chord::new(Mods::SHIFT, Key::A), false, &Active::NONE), Lookup::None);
}

#[test]
fn the_click_recorder_waits_for_a_button_and_rejects_a_fourth_input() {
    let layout = Layout::new();
    let mut recorder = Recorder::new();
    let shift_alt = Mods { alt: true, ..Mods::SHIFT };
    assert_eq!(recorder.click(&layout, shift_alt, &[Key::K], Button::Middle, true), ClickRecorded::TooMany);
    assert_eq!(recorder.click(&layout, Mods::SHIFT, &[Key::K, Key::J], Button::Middle, true), ClickRecorded::TooMany);
    let recorded = recorder.click(&layout, Mods::SHIFT, &[Key::K], Button::Middle, true);
    assert_eq!(recorded, ClickRecorded::Click(Click::new(Mods::SHIFT, Button::Middle).with_key(Key::K)));
    // A plain primary click goes on to the control under the pointer unless the row binds plain clicks (a gesture).
    assert_eq!(recorder.click(&layout, Mods::NONE, &[], Button::Primary, false), ClickRecorded::PassOn);
    assert_eq!(recorder.click(&layout, Mods::NONE, &[], Button::Primary, true), ClickRecorded::Click(Click::new(Mods::NONE, Button::Primary)));
    assert!(matches!(recorder.click(&layout, Mods::SHIFT, &[], Button::Primary, false), ClickRecorded::Click(_)));
}
