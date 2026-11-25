//! Recording through the dialog: the recorder takes every key, the state decides what a chord means.

use craft_keymap::{Chord, Key as ChordKey, Mods, Platform};
use craft_ui::testing::trial;
use egui::{Event, Key, Modifiers};

use super::fixture::Rig;

/// While recording, Tab, an arrow and Shift+Escape are chords, not focus moves or a close.
#[trial]
fn recording_takes_tab_arrows_and_shift_escape() {
    let mut rig = Rig::tuned(Platform::Mac, |_| {});
    let mut current = "Save: ⌘S".to_owned();
    for (key, modifiers, expected, shown) in [
        (Key::Tab, Modifiers::NONE, "Tab", "⇥"),
        (Key::ArrowDown, Modifiers::NONE, "Down", "↓"),
        (Key::Escape, Modifiers::SHIFT, "Shift+Escape", "⇧⎋"),
    ] {
        rig.click(&current);
        rig.press(modifiers, key);
        assert_eq!(rig.bindings("file.save"), [expected]);
        current = format!("Save: {shown}");
        assert!(rig.has(&current));
    }
    assert!(rig.is_open(), "Shift+Escape did not close the dialog");
}

/// A real keyboard sends each modifier key as a press of its own before the chord's key (Alt, then Shift, then J for
/// Alt+Shift+J). The recorder waits through them and records the whole chord. Guards against a recorder that took the
/// Alt press as the chord and refused it, so no chord with a modifier could be recorded (#164).
#[trial]
fn a_modifier_pressed_alone_records_nothing() {
    let mut rig = Rig::tuned(Platform::Mac, |_| {});
    let before = rig.bindings("file.save");
    rig.click("Save: ⌘S");
    let (alt, alt_shift) = (Modifiers::ALT, Modifiers::ALT | Modifiers::SHIFT);
    let key = |key: Key, modifiers: Modifiers, pressed: bool| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers };
    rig.fixture.frame(vec![Event::ModifiersChanged(alt), key(Key::AltLeft, alt, true)]);
    rig.fixture.frame(vec![Event::ModifiersChanged(alt_shift), key(Key::ShiftLeft, alt_shift, true)]);
    rig.pass();
    assert_eq!(rig.bindings("file.save"), before, "the modifier presses recorded nothing");
    assert!(rig.shared.borrow().state.is_recording(), "the recorder still waits for the chord's key");

    rig.fixture.frame(vec![key(Key::J, alt_shift, true)]);
    rig.fixture.frame(vec![
        key(Key::J, alt_shift, false),
        key(Key::ShiftLeft, alt, false),
        Event::ModifiersChanged(alt),
        key(Key::AltLeft, Modifiers::NONE, false),
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    rig.pass();
    let recorded = Chord::new(Mods { alt: true, shift: true, ..Mods::NONE }, ChordKey::J).to_string();
    assert_eq!(rig.bindings("file.save"), [recorded], "the whole chord is recorded");
}
