//! The runtime's keymap follows the user's overrides by value: an app that hands its overrides anew on every frame
//! builds a keymap only when their entries change.

use craft_keymap::Overrides;
use craft_ui::runtime::commands::{CommandInput, keymap_builds};
use craft_ui::testing::{Fixture, trial};
use std::sync::Arc;

/// Overrides that bind the trial's command to `chord`.
fn overrides(chord: &str) -> CommandInput {
    let mut overrides = Overrides::new();
    assert!(overrides.insert("trial.command", vec![chord.to_owned()]), "the trial's override fits");
    CommandInput::new().overrides(Arc::new(overrides))
}

/// Count relation: equal overrides handed as a new value on every frame build no keymap after the first; changed
/// overrides build one.
#[trial]
fn equal_overrides_handed_on_every_frame_build_the_keymap_once() {
    let mut fixture = Fixture::new(|_| {});
    fixture.commands(overrides("Cmd+K"));
    fixture.idle(2);
    let before = keymap_builds();
    for _ in 0..4 {
        fixture.commands(overrides("Cmd+K"));
        fixture.idle(1);
    }
    assert_eq!(keymap_builds(), before, "overrides equal to the built ones build no keymap");
    fixture.commands(overrides("Cmd+J"));
    fixture.idle(2);
    assert!(keymap_builds() > before, "changed overrides build a keymap");
}
