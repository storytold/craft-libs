//! Live validation in the Save Document Preset pane.

use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::patterns::presets::{GroupPath, PresetLibrary};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};

#[trial]
fn preset_names_are_checked_before_submit() {
    let mut presets = PresetLibrary::new();
    presets.add(&GroupPath::root(), "Poster", DocumentOptions::default()).unwrap();
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved(Bind::bound(&mut presets)).show(ui);
        assert!(shown.result.is_none());
        assert_eq!(presets.items().len(), 1);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let save = fixture.by_label("Save Document Preset").unwrap();
    fixture.click(&save).idle(10);
    let disabled = |f: &Fixture| f.tree().is_disabled_key(f.by_label("Save Preset").unwrap().node);
    let shows = |f: &Fixture, text: &str| f.texts().iter().any(|painted| painted.text == text);
    let blank = "The preset name is empty.";
    let taken = "A preset with this name already exists.";
    assert!(!disabled(&fixture));
    fixture.key(Key::Backspace, Modifiers::NONE).idle(4);
    assert!(disabled(&fixture) && shows(&fixture, blank));
    fixture.type_text("  ").idle(4);
    assert!(disabled(&fixture) && shows(&fixture, blank));
    fixture.type_text("Poster").idle(4);
    assert!(disabled(&fixture) && shows(&fixture, taken));
    fixture.type_text("s").idle(4);
    assert!(!disabled(&fixture) && !shows(&fixture, taken));
    fixture.key(Key::Backspace, Modifiers::NONE).idle(4);
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(disabled(&fixture) && shows(&fixture, taken));
}
