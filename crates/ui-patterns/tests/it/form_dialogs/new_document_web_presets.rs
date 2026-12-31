//! Changing Web cards after editing the document details.

use craft_behavior::MotionMode;
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn another_web_card_replaces_an_edited_width_and_enables_artboards() {
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let bound = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    let tab = fixture.by_label("Web").expect("Web tab");
    fixture.click(&tab).settle();
    let pick = |fixture: &mut Fixture, name: &str| {
        let point = fixture.texts().iter().find(|text| text.text == name).expect("a visible Web card").rect.center();
        fixture.advance(1.0).click_at(point).settle();
    };
    pick(&mut fixture, "Web Most Common");
    let original = options.borrow().size;
    let width = fixture.by_label("Width").expect("width");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("1234").key(Key::Tab, Modifiers::NONE).settle();
    let artboards = fixture.by_label("Artboards").expect("artboards");
    fixture.click(&artboards).settle();
    assert!(!options.borrow().artboard);
    let edited = options.borrow().size;
    assert_ne!(edited, original);
    pick(&mut fixture, "Web Medium");
    assert_ne!(options.borrow().size, edited);
    assert_ne!(options.borrow().size, original);
    assert!(options.borrow().artboard);
    pick(&mut fixture, "Web Most Common");
    assert_eq!(options.borrow().size, original);
}
