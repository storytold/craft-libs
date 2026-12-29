//! Integration tests of craft-keymap: layout.

use craft_keymap::{Chord, Key, KeyInput, KeyTable, Layout, Mods, Platform};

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

/// What the keys of a layout type without modifiers, as the platform reports it, by their US names.
fn table(keys: &[(Key, char)]) -> KeyTable {
    keys.iter().copied().collect()
}

fn german() -> KeyTable {
    let keys = [
        (Key::Minus, 'ß'),
        (Key::Equals, '´'),
        (Key::OpenBracket, 'ü'),
        (Key::CloseBracket, '+'),
        (Key::Semicolon, 'ö'),
        (Key::Quote, 'ä'),
        (Key::Backslash, '#'),
        (Key::Slash, '-'),
        (Key::Y, 'z'),
        (Key::Z, 'y'),
    ];
    table(&keys)
}

fn russian() -> KeyTable {
    table(&[(Key::Q, 'й'), (Key::OpenBracket, 'х'), (Key::Semicolon, 'ж'), (Key::Slash, '.'), (Key::Period, 'ю'), (Key::Comma, 'б')])
}

/// AZERTY: the digit row types punctuation and accented letters.
fn french() -> KeyTable {
    table(&[(Key::Num2, 'é'), (Key::Num6, '-'), (Key::Minus, ')'), (Key::OpenBracket, '^'), (Key::Quote, 'ù'), (Key::Q, 'a'), (Key::Semicolon, 'm')])
}

#[test]
fn a_shortcut_names_the_key_of_the_reported_layout_before_anything_is_typed() {
    let shown = |layout: &Layout, text: &str| chord(text).display_for(Platform::Linux, layout);
    let mut layout = Layout::new().with_table(german());
    assert_eq!(shown(&layout, "Ctrl+["), "Ctrl+Ü");
    assert_eq!(shown(&layout, "Ctrl+="), "Ctrl+´", "a dead key is named by its accent");
    assert_eq!(chord("Ctrl+[").spoken_for(Platform::Linux, &layout), "Ctrl+Ü", "a screen reader hears the same key");
    assert_eq!(shown(&layout, "Ctrl+/"), "Ctrl+/", "the key types `-`, which has a key of its own");
    assert_eq!(shown(&layout, "Ctrl+Z"), "Ctrl+Z", "letters keep their names");

    // Typing on the layout before taught other characters: the platform's table wins.
    layout.observe(Key::OpenBracket, Mods::NONE, "ü");
    layout.set_table(Some(russian()));
    assert_eq!(shown(&layout, "Ctrl+["), "Ctrl+Х");
    assert_eq!(shown(&layout, "Ctrl+Q"), "Ctrl+Q", "also on a layout that is not Latin");
    assert_eq!(shown(&layout, "Ctrl+="), "Ctrl+=", "a key the table leaves out keeps its US name");

    let azerty = Layout::new().with_table(french());
    assert_eq!(shown(&azerty, "Ctrl+2"), "Ctrl+2", "digits keep their names");
    assert_eq!(shown(&azerty, "Ctrl+-"), "Ctrl+-", "the 6 key types `-`");

    // Without a table, the names come from typing again.
    layout.set_table(None);
    assert_eq!(shown(&layout, "Ctrl+["), "Ctrl+Ü");
}

/// Some Indic layouts have a key for a joiner, which draws nothing.
#[test]
fn a_key_that_types_an_invisible_character_keeps_its_us_name() {
    for typed in ['\u{200D}', '\u{200C}', '\u{00A0}', '\u{200F}'] {
        let layout = Layout::new().with_table(table(&[(Key::Equals, typed)]));
        assert_eq!(chord("Ctrl+=").display_for(Platform::Linux, &layout), "Ctrl+=", "{typed:?}");
    }
}

/// A label is never the name of another key, nor a character that looks like one: a capital the key does not show is
/// left out. The keys are those of Azerbaijani, Belgian, German and Russian.
#[test]
fn a_label_never_names_another_key() {
    for (typed, label) in [('ı', "ı"), ('µ', "µ"), ('ß', "ß"), ('ü', "Ü"), ('х', "Х")] {
        let layout = Layout::new().with_table(table(&[(Key::Semicolon, typed)]));
        let shown = chord("Ctrl+;").display_for(Platform::Linux, &layout);
        assert_eq!(shown, format!("Ctrl+{label}"));
        assert!(Chord::parse(&shown).is_err(), "{shown} reads as another shortcut");
    }
}

/// Hindi and other layouts have keys that type only a mark, which would be drawn on the `+` before it.
#[test]
fn a_mark_is_shown_on_a_dotted_circle() {
    for typed in ['\u{093C}', '\u{0943}', '\u{064B}'] {
        let layout = Layout::new().with_table(table(&[(Key::Equals, typed)]));
        assert_eq!(chord("Ctrl+=").display_for(Platform::Linux, &layout), format!("Ctrl+\u{25CC}{typed}"));
    }
}

/// The table names keys and no more: every press means the same chords with it as without, on each layout and after
/// typing on it.
#[test]
fn the_reported_table_never_changes_what_a_press_runs() {
    let keys: Vec<Key> = ["Q", "W", "Z", "Y", "2", "6", "0", "[", "]", "-", "=", ";", "'", "\\", "/", ",", ".", "+", "?"]
        .into_iter()
        .map(|name| Key::parse(name).unwrap())
        .collect();
    let mods = ["Q", "Shift+Q", "Cmd+Q", "Cmd+Shift+Q", "Alt+Q"].map(|text| chord(text).mods);
    for table in [german(), russian(), french()] {
        for typed_before in [None, Some((Key::OpenBracket, "ü")), Some((Key::Q, "a")), Some((Key::Q, "й")), Some((Key::OpenBracket, "["))] {
            let mut learned = Layout::new();
            if let Some((key, text)) = typed_before {
                learned.observe(key, Mods::NONE, text);
            }
            let mut named = learned.clone().with_table(table.clone());
            for &physical in &keys {
                for &typed in &keys {
                    for &mods in &mods {
                        let press = KeyInput::new(mods).with_typed(typed).with_physical(physical);
                        assert_eq!(named.candidates(&press), learned.candidates(&press), "{press:?}");
                        assert_eq!(named.adjust(press, "x"), learned.adjust(press, "x"), "{press:?}");
                    }
                }
            }
        }
    }
}
