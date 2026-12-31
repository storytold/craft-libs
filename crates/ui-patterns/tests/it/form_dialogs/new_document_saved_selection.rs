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
fn deleting_a_saved_row_matched_by_the_draft_loads_its_replacement() {
    delete_inferred_row(false);
}

#[trial]
fn deleting_a_saved_row_keeps_the_customized_artboard_setting() {
    delete_inferred_row(true);
}

fn delete_inferred_row(customize: bool) {
    let mut first = DocumentOptions::default();
    first.size = PixelSize::new(840, 600);
    let mut second = first.clone();
    second.size = PixelSize::new(920, 600);
    let mut library = PresetLibrary::new();
    library.add(&GroupPath::root(), "Banner", first.clone()).unwrap();
    library.add(&GroupPath::root(), "Poster", second).unwrap();
    let options = Rc::new(RefCell::new(first));
    let saved = Rc::new(RefCell::new(library));
    let events = Rc::new(RefCell::new(Vec::new()));
    let (held, stored, reported) = (Rc::clone(&options), Rc::clone(&saved), Rc::clone(&events));
    let mut tab = "saved".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let shown = NewDocumentDialog::new(Bind::bound(&mut *held.borrow_mut()))
            .saved(Bind::bound(&mut *stored.borrow_mut()))
            .tab(Bind::bound(&mut tab))
            .show(ui);
        reported.borrow_mut().extend(shown.presets);
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    if customize {
        let button = fixture.by_label("Artboards").expect("artboards");
        fixture.click(&button).idle(8);
        assert!(options.borrow().artboard);
    }
    let delete = fixture.by_label("Delete").expect("Delete for the matching row");
    fixture.click(&delete).idle(10);
    let remaining: Vec<_> = saved.borrow().items().into_iter().map(|item| item.name.clone()).collect();
    assert_eq!(remaining, ["Poster"]);
    assert!(matches!(events.borrow().as_slice(),[NamedPresetEvent::Delete(name)] if name=="Banner"));
    if customize {
        assert!(options.borrow().artboard);
        assert_eq!(options.borrow().size.width, 840);
    } else {
        assert_eq!(options.borrow().size.width, 920);
    }
}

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
