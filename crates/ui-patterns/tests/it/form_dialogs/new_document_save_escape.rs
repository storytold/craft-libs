use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::patterns::presets::{GroupPath, PresetLibrary};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[trial]
fn escape_drops_only_the_name_then_the_next_escape_closes() {
    let mut presets = PresetLibrary::new();
    presets.add(&GroupPath::root(), "Saved 1", DocumentOptions::default()).unwrap();
    let library = Rc::new(RefCell::new(presets));
    let closed = Rc::new(Cell::new(false));
    let (saved, done) = (library.clone(), closed.clone());
    let mut options = DocumentOptions::default();
    let mut fixture = Fixture::new(move |ui| {
        let mut bound = saved.borrow().clone();
        let shown = NewDocumentDialog::new(Bind::bound(&mut options)).saved(Bind::bound(&mut bound)).show(ui);
        done.set(done.get() || shown.closed.is_some());
        *saved.borrow_mut() = bound;
    });
    fixture.room(Vec2::new(1400.0, 1000.0)).idle(30);
    fixture.type_text("Untouched").idle(4);
    for _ in 0..2 {
        let icon = fixture.by_label("Save Document Preset").unwrap();
        fixture.click(&icon).idle(10);
        assert!(fixture.texts().iter().any(|text| text.text == "Saved 2"));
        fixture.type_text("Discarded").idle(4);
        assert!(fixture.texts().iter().any(|text| text.text == "Discarded"));
        fixture.key(Key::Escape, Modifiers::NONE).idle(10);
        assert!(!closed.get());
        assert!(fixture.by_label("Preset Name").is_none());
        assert!(fixture.texts().iter().any(|text| text.text == "Untouched"));
        assert_eq!(library.borrow().items().len(), 1);
        assert_eq!(fixture.platform_tree().focused_key(), fixture.by_label("Save Document Preset").unwrap().node);
    }
    fixture.key(Key::Escape, Modifiers::NONE).idle(4);
    assert!(closed.get());
}
