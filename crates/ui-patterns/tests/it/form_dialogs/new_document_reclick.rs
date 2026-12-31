//! Editing the details does not turn a second click on the same card into a reset.

use craft_behavior::MotionMode;
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn pick(fixture: &mut Fixture, title: &str) {
    let point = fixture.texts().iter().find(|text| text.text == title).expect("a visible Web card").rect.center();
    fixture.advance(1.0).click_at(point).settle();
}

#[trial]
fn picking_the_same_card_keeps_an_edited_width() {
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let bound = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    let tab = fixture.by_label("Web").expect("the Web tab");
    fixture.click(&tab).settle();
    pick(&mut fixture, "Web Most Common");
    let original = options.borrow().size;
    let width = fixture.by_label("Width").expect("the width field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("1234").key(Key::Tab, Modifiers::NONE).settle();
    let edited = options.borrow().size;
    assert_ne!(edited.width, original.width);
    pick(&mut fixture, "Web Most Common");
    assert_eq!(options.borrow().size, edited);
    pick(&mut fixture, "Web Large");
    assert_ne!(options.borrow().size, edited);
    pick(&mut fixture, "Web Most Common");
    assert_eq!(options.borrow().size, original);
}
