//! Integration tests of craft-keymap: layout.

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

#[test]
fn period_comma_on_non_qwerty_layouts() {
    let p = Platform::Windows;

    // Dvorak: physical Period holds V, physical Comma holds W.
    // Ctrl+Shift+V (physical Period) must resolve to Ctrl+Shift+V, not Ctrl+Shift+.
    // Pass through adjust to confirm it no longer rewrites Period/Comma Cmd chords.
    let mut layout = Layout::new();
    let dvorak_ctrl_shift_v = layout.adjust(at("Cmd+Shift+V", Key::Period), "");
    assert_eq!(texts(&layout.candidates(&dvorak_ctrl_shift_v)), ["Ctrl+Shift+V"]);
    assert!(!layout.matches(&chord("Ctrl+Shift+."), &dvorak_ctrl_shift_v, p));
    assert!(layout.matches(&chord("Ctrl+Shift+V"), &dvorak_ctrl_shift_v, p));

    // Dvorak: Ctrl+W (physical Comma) must resolve to Ctrl+W, not Ctrl+,
    let dvorak_ctrl_w = layout.adjust(at("Cmd+W", Key::Comma), "");
    assert_eq!(texts(&layout.candidates(&dvorak_ctrl_w)), ["Ctrl+W"]);
    assert!(!layout.matches(&chord("Ctrl+,"), &dvorak_ctrl_w, p));
    assert!(layout.matches(&chord("Ctrl+W"), &dvorak_ctrl_w, p));

    // Dvorak: Ctrl+Shift+W (physical Comma) must resolve to Ctrl+Shift+W, not Ctrl+Shift+,
    let dvorak_ctrl_shift_w = layout.adjust(at("Cmd+Shift+W", Key::Comma), "");
    assert_eq!(texts(&layout.candidates(&dvorak_ctrl_shift_w)), ["Ctrl+Shift+W"]);
    assert!(!layout.matches(&chord("Ctrl+Shift+,"), &dvorak_ctrl_shift_w, p));

    // German/Nordic Cmd+Shift+. (typed :, unshifted .): candidates must include both Cmd+: and
    // Cmd+Shift+. — apps binding Cmd+: match first, apps binding Cmd+Shift+. match second.
    // With a learned Comma mapping present, Ctrl+; must still not gain a Ctrl+Shift+, candidate.
    let mut german = Layout::new();
    german.observe(Key::Comma, Mods::NONE, ","); // layout has seen Comma → ','
    let semicolon = german.adjust(at("Cmd+Shift+;", Key::Comma), "");
    assert!(german.matches(&chord("Ctrl+;"), &semicolon, p));
    assert!(!german.matches(&chord("Ctrl+Shift+,"), &semicolon, p), "learned comma must not add Ctrl+Shift+, for Ctrl+;");

    let german_cmd_shift_period = german.adjust(at("Cmd+Shift+:", Key::Period).with_unshifted(Key::Period), "");
    assert_eq!(texts(&german.candidates(&german_cmd_shift_period)), ["Cmd+:", "Cmd+Shift+.", "Cmd+Shift+;"]);
    assert!(german.matches(&chord("Cmd+:"), &german_cmd_shift_period, Platform::Mac));
    assert!(german.matches(&chord("Cmd+Shift+."), &german_cmd_shift_period, Platform::Mac));
}
