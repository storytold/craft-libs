//! Editing dimensions and resolution with a decimal comma locale.

use craft_behavior::Reader;
use craft_host::{AppInfo, Host};
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

#[trial]
fn decimal_point_and_comma_edit_the_same_document_fields() {
    let (i18n, problems) = craft_i18n::I18n::from_owned([("de".to_owned(), String::new(), "@id\ttrial.save\tSpeichern\n".to_owned())], &["de"]);
    assert!(problems.is_empty());
    i18n.set_format(craft_i18n::Format::from_tag("de"));
    let host = Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build());
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let values = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *values.borrow_mut())).show(ui);
    });
    fixture.host(host).room(Vec2::new(1400.0, 1000.0)).idle(30);
    let mut enter = |field: &str, text: &str| {
        let input = fixture.by_label(field).expect("a number field");
        fixture.click(&input).key(Key::A, Modifiers::COMMAND).type_text(text).key(Key::Tab, Modifiers::NONE).idle(6);
    };
    enter("Resolution", "72.456");
    assert!((options.borrow().pixels_per_inch - 72.456).abs() < 0.0001);
    enter("Width", "12.6");
    assert_eq!(options.borrow().size.width, 13);
    enter("Height", "14.6");
    assert_eq!(options.borrow().size.height, 15);
    enter("Width", "16,6");
    assert_eq!(options.borrow().size.width, 17);
    enter("Resolution", "1.234,5");
    assert!((options.borrow().pixels_per_inch - 1234.5).abs() < 0.0001);
    enter("Resolution", "72,456");
    assert!((options.borrow().pixels_per_inch - 72.456).abs() < 0.0001);
    let other = Reader::new().decimal(',').group('.');
    assert_eq!(other.read("72.456", None).unwrap(), 72456.0);
    let input = other.accept_decimal_point();
    for split in ["1 .5", "1. 5", "1 .567", "1. 567"] {
        assert!(input.read(split, None).is_err(), "{split}");
    }
    assert_eq!(input.read("1. 234,5", None).unwrap(), 1234.5);
    assert_eq!(input.read("1 234.5", None).unwrap(), 1234.5);
    assert_eq!(input.read("1.5 + 2", None).unwrap(), 3.5);
}
