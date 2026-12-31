//! The Saved list applies its selected settings without renaming the document.

use craft_behavior::PixelSize;
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::patterns::presets::{GroupPath, NamedPresetEvent, PresetLibrary};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn saved_tab_applies_the_first_card_and_loads_a_replacement_on_delete() {
    let mut library = PresetLibrary::new();
    for (name, width) in [("Banner", 840), ("Poster", 920), ("Sign", 960)] {
        let mut saved = DocumentOptions::default();
        saved.name = name.into();
        saved.size = PixelSize::new(width, 600);
        library.add(&GroupPath::root(), name, saved).unwrap();
    }
    let mut initial = DocumentOptions::default();
    initial.name = "My document".into();
    let options = Rc::new(RefCell::new(initial));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, reported) = (Rc::clone(&options), Rc::clone(&events));
    let mut fixture = Fixture::new(move |ui| {
        let shown = NewDocumentDialog::new(Bind::bound(&mut *held.borrow_mut()))
            .saved(Bind::bound(&mut library))
            .saved_after_recent(true)
            .grey_create_on_empty_saved(true)
            .show(ui);
        reported.borrow_mut().extend(shown.presets);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    let tab = fixture.by_label("Saved").expect("Saved");
    fixture.click(&tab).idle(10);
    assert_eq!(options.borrow().size.width, 840);
    assert_eq!(options.borrow().name, "My document");
    let delete = fixture.by_label("Delete").expect("the first row's Delete button");
    fixture.click(&delete).idle(10);
    assert_eq!(options.borrow().size.width, 920);
    fixture.key(Key::Delete, Modifiers::NONE).idle(10);
    assert_eq!(options.borrow().size.width, 960);
    fixture.key(Key::Delete, Modifiers::NONE).idle(10);
    assert_eq!(options.borrow().name, "My document");
    let removed: Vec<_> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            NamedPresetEvent::Delete(name) => Some(name.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(removed, ["Banner", "Poster", "Sign"]);
    assert!(fixture.tree().is_disabled_key(fixture.by_label("Create").unwrap().node));
}
