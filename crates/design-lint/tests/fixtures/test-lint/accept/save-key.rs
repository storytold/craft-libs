//! Well-formed keys, keys that the check cannot read, and calls that expect the panic.

const KEY: SaveKey = SaveKey::new("craft_dialogs.export.place");

#[trial]
fn the_keyboard_scrolls_a_resizable_popup_to_the_active_row() {
    let picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog)
        .remember_popup_size(SaveKey::new("craft_font_manager_tests.font_picker_keyboard_viewport"));
    let window = SaveKey::named(format!("craft_shell.window.{}", document.id));
    assert_ne!(window, SaveKey::named("craft_shell2.window"));
    assert_ne!(SaveKey::new(NAME), KEY);
    assert_eq!(picker.key(), OtherKey::new("plain"));
}

#[test]
#[should_panic(expected = "a SaveKey is `crate_prefix.name`")]
fn a_key_needs_a_prefix() {
    SaveKey::new("place");
}

#[test]
fn malformed_keys_panic() {
    assert!(std::panic::catch_unwind(|| SaveKey::new("place")).is_err());
    assert!(panics(|| SaveKey::new(".place")));
    let bad = || SaveKey::new("place.");
    assert!(std::panic::catch_unwind(AssertUnwindSafe(bad)).is_err());
}
