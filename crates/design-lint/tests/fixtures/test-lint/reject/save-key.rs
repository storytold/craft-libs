//! craft-font-manager's `picker.rs`, whose key had no crate prefix and panicked when the test ran.

#[trial]
fn the_keyboard_scrolls_a_resizable_popup_to_the_active_row() {
    let mut fx = Fixture::new(move |ui| {
        let mut picker = FontPicker::new("Font family", Bind::bound(&mut family), &catalog);
        if resizable {
            picker = picker.remember_popup_size(SaveKey::new("font_picker_keyboard_viewport"));
        }
        picker.show(ui);
    });
    assert!(fx.settle().by_label("Zulu 12").is_some());
}

#[trial]
fn each_part_of_a_key_is_needed() {
    let named = craft_ui::contract::SaveKey::named(".export");
    let props = ContainerProps::new().save(SaveKey::new("craft_dialogs."));
    assert_ne!(named, SaveKey::new("Craft-Dialogs.export"));
    assert!(props.save.is_some());
}

/// The key is made before the call that would catch its panic.
#[test]
fn a_key_outlives_a_panic() {
    let kept = SaveKey::new("place");
    assert!(std::panic::catch_unwind(|| slot(kept).set(1)).is_err());
    Fixture::new(|ui| FontPicker::new("Font").remember_popup_size(SaveKey::new("size")).show(ui));
}

/// Code outside tests panics the same way when it runs.
pub fn remembered() -> SaveKey {
    SaveKey::new("")
}

/// The first call is outside `catch_unwind`, so its panic ends the test.
#[test]
fn a_closure_also_runs_outside_the_catch() {
    let bad = || SaveKey::new("place");
    bad();
    assert!(std::panic::catch_unwind(bad).is_err());
}

impl Rig {
    fn remember(&self) {
        let slot = || SaveKey::new("place");
        self.run(slot);
    }

    fn remember_through_another_closure(&self) {
        let slot = || SaveKey::new("place");
        let run = || slot();
        run();
        assert!(std::panic::catch_unwind(slot).is_err());
    }

    fn remember_through_another_name(&self) {
        let slot = || SaveKey::new("place");
        let run = slot;
        run();
        assert!(std::panic::catch_unwind(slot).is_err());
    }
}
