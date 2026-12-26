//! Integration tests of craft-keymap: layout.

#[cfg(feature = "egui")]
use craft_keymap::NumpadKeys;
use craft_keymap::{Chord, Key, KeyInput, Layout, Mods, Platform};

fn chord(text: &str) -> Chord {
    Chord::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// A press as egui reports it at the US position `physical`: the modifiers held and the logical
/// key, which is the physical key when the character typed has no key (`ф`, `é`, `ข`).
fn at(reported: &str, physical: Key) -> KeyInput {
    let c = chord(reported);
    KeyInput::new(c.mods).with_typed(c.key).with_physical(physical)
}

fn texts(chords: &[Chord]) -> Vec<String> {
    chords.iter().map(Chord::to_string).collect()
}

#[test]
fn reported_cases_match_only_the_chord_the_press_means() {
    let p = Platform::Windows;
    let arabic = Layout::new().with_latin(false);
    let ctrl_shift_d = at("Cmd+Shift+]", Key::D);
    assert!(arabic.matches(&chord("Ctrl+Shift+D"), &ctrl_shift_d, p));
    assert!(!arabic.matches(&chord("Ctrl+Shift+]"), &ctrl_shift_d, p), "Arabic Ctrl+Shift+D must not run Ctrl+Shift+]");

    let dvorak_russian_q = at("Cmd+Q", Key::Q).with_latin('\'');
    assert!(!Layout::new().with_latin(false).matches(&chord("Ctrl+Q"), &dvorak_russian_q, p), "Dvorak + Russian й must not quit");

    let qwerty_cmd = at("Cmd+K", Key::V).with_latin('v');
    assert!(Layout::new().matches(&chord("Cmd+V"), &qwerty_cmd, Platform::Mac));
    assert!(!Layout::new().matches(&chord("Cmd+K"), &qwerty_cmd, Platform::Mac), "⌘V must not open the command palette");

    let german = Layout::new();
    let slash = at("Cmd+Shift+/", Key::Num7);
    assert_eq!(texts(&german.candidates(&slash)), ["Cmd+/", "Cmd+Shift+7"]);
    assert!(german.matches(&chord("⌘/"), &slash, Platform::Mac));
    // A US-written ⌘? binding is reached with German's ⇧ß, not with ⇧7.
    assert!(!german.matches(&chord("Cmd+Shift+/"), &slash, p));
    assert_eq!(texts(&german.candidates(&at("Cmd+Shift+?", Key::Minus))), ["Cmd+?", "Cmd+Shift+/"]);
    // German Ctrl+; is Ctrl+Shift+, and must not run a Ctrl+Shift+, (font size) binding.
    let semicolon = at("Cmd+Shift+;", Key::Comma);
    assert!(german.matches(&chord("Ctrl+;"), &semicolon, p));
    assert!(!german.matches(&chord("Ctrl+Shift+,"), &semicolon, p));

    // AZERTY's 6 key types -: Ctrl+- first, then Ctrl+6.
    assert_eq!(texts(&Layout::new().candidates(&at("Cmd+-", Key::Num6))), ["Cmd+-", "Cmd+6"]);
    // Zoom keys: + also runs =, and Shift+= runs +.
    assert_eq!(texts(&Layout::new().candidates(&at("Cmd+Shift++", Key::Equals))), ["Cmd++", "Cmd+Shift+=", "Cmd+="]);
    assert_eq!(texts(&Layout::new().candidates(&KeyInput::new(Mods::SHIFT).with_typed(Key::Equals))), ["Shift+=", "+"]);
}

#[cfg(feature = "egui")]
/// The number pad's keys, with the key egui reports each one as typing with Num Lock on.
const PAD: &[(egui::Key, egui::Key)] = &[
    (egui::Key::Numpad0, egui::Key::Num0),
    (egui::Key::Numpad1, egui::Key::Num1),
    (egui::Key::Numpad2, egui::Key::Num2),
    (egui::Key::Numpad3, egui::Key::Num3),
    (egui::Key::Numpad4, egui::Key::Num4),
    (egui::Key::Numpad5, egui::Key::Num5),
    (egui::Key::Numpad6, egui::Key::Num6),
    (egui::Key::Numpad7, egui::Key::Num7),
    (egui::Key::Numpad8, egui::Key::Num8),
    (egui::Key::Numpad9, egui::Key::Num9),
    (egui::Key::NumpadEnter, egui::Key::Enter),
    (egui::Key::NumpadAdd, egui::Key::Plus),
    (egui::Key::NumpadSubtract, egui::Key::Minus),
    (egui::Key::NumpadMultiply, egui::Key::NumpadMultiply),
    (egui::Key::NumpadDivide, egui::Key::Slash),
    (egui::Key::NumpadDecimal, egui::Key::Period),
    (egui::Key::NumpadEqual, egui::Key::Equals),
];

/// A press as egui reports it: `key` typed at the position `physical`.
#[cfg(feature = "egui")]
fn reported(key: egui::Key, physical: egui::Key, modifiers: egui::Modifiers) -> KeyInput {
    let event = egui::Event::Key { key, physical_key: Some(physical), pressed: true, repeat: false, modifiers };
    KeyInput::from_egui(&event, Platform::Windows).expect("a key event")
}

#[cfg(feature = "egui")]
fn own_first() -> Layout {
    let mut layout = Layout::new();
    layout.set_numpad_keys(NumpadKeys::OwnFirst);
    layout
}

/// By default a pad press is the key it types and nothing else; the pad's `*`, which types no key, is none. A layout
/// that reads the pad's own keys tries that chord first and then the same ones.
#[cfg(feature = "egui")]
#[test]
fn a_pad_press_is_the_typed_key_until_the_layout_reads_the_pads_own() {
    for &(pad, typed) in PAD {
        for modifiers in [egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::COMMAND] {
            let press = reported(typed, pad, modifiers);
            // Without a position, as a press on a key the keymap cannot name.
            let unplaced = match Key::from_egui(typed).filter(|key| !key.is_numpad()) {
                Some(key) => Layout::new().candidates(&KeyInput::new(press.mods).with_typed(key)),
                None => Vec::new(),
            };
            assert_eq!(Layout::new().candidates(&press), unplaced, "{pad:?} {modifiers:?}");
            let own = Chord::new(press.mods, Key::from_egui(pad).expect("a key of the keymap"));
            assert_eq!(own_first().candidates(&press), [vec![own], unplaced].concat(), "{pad:?} {modifiers:?}");
            assert_eq!(own_first().resolve(&press), Some(own), "the recorder's chord");
        }
    }
}

/// With Num Lock off the pad types navigation and editing keys, which stay those keys.
#[cfg(feature = "egui")]
#[test]
fn a_pad_press_that_navigates_is_the_typed_key() {
    use egui::Key as E;
    let off = [
        (E::Numpad8, E::ArrowUp),
        (E::Numpad2, E::ArrowDown),
        (E::Numpad4, E::ArrowLeft),
        (E::Numpad6, E::ArrowRight),
        (E::Numpad7, E::Home),
        (E::Numpad1, E::End),
        (E::Numpad9, E::PageUp),
        (E::Numpad3, E::PageDown),
        (E::Numpad0, E::Insert),
        (E::NumpadDecimal, E::Delete),
    ];
    for (pad, typed) in off {
        let press = reported(typed, pad, egui::Modifiers::NONE);
        let key = Key::from_egui(typed).expect("a key of the keymap");
        assert_eq!(own_first().candidates(&press), [Chord::plain(key)], "{pad:?}");
    }
}

/// Every pad key reads back from its name, its egui key and its chord's text, and shows with a space in its name.
#[cfg(feature = "egui")]
#[test]
fn a_pad_keys_name_text_and_egui_key_are_that_key() {
    for &(pad, _) in PAD {
        let key = Key::from_egui(pad).expect("a key of the keymap");
        assert!(key.is_numpad(), "{key:?}");
        assert_eq!(key.to_egui(), pad);
        assert_eq!(Key::parse(key.name()), Some(key));
        assert_eq!(chord(&Chord::new(Mods::CMD, key).to_string()), Chord::new(Mods::CMD, key));
        assert!(Chord::plain(key).display(Platform::Mac).starts_with("Numpad "), "{key:?}");
    }
}
