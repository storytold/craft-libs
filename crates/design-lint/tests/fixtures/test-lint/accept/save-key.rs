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

/// The first `key` is another closure than the one that panics, and `run` calls `bad` only where the panic is caught.
#[test]
fn only_caught_calls_make_malformed_keys() {
    let key = || SaveKey::new("craft_dialogs.export");
    assert_eq!(key(), KEY);
    let key = || SaveKey::new("export");
    assert!(std::panic::catch_unwind(key).is_err());
    let bad = || SaveKey::new("place");
    let run = || bad();
    assert!(std::panic::catch_unwind(run).is_err());
    assert!(std::panic::catch_unwind(bad).is_err());
    if let Some(bad) = callback {
        bad();
    }
    match other {
        Some(bad) => bad(),
        None => {}
    }
    let bad = || SaveKey::new("place");
    if let Some(Callbacks { bad: other }) = callbacks {
        assert!(std::panic::catch_unwind(bad).is_err());
        other();
    }
    let bad = || SaveKey::new("place");
    let bad = AssertUnwindSafe(bad);
    assert!(std::panic::catch_unwind(bad).is_err());
}

impl Rig {
    fn expects_a_prefix(&self) -> bool {
        let bad = || SaveKey::new("place");
        std::panic::catch_unwind(bad).is_err()
    }
}

trait Prefixed {
    fn expects_a_prefix(&self) -> bool {
        let bad = || SaveKey::new("place");
        std::panic::catch_unwind(bad).is_err()
    }
}
