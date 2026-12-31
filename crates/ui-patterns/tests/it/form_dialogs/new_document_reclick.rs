//! Editing the details does not turn a second click on the same card into a reset.

use craft_behavior::MotionMode;
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog};
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn pick(fixture: &mut Fixture, title: &str) {
    let point = fixture.texts().iter().find(|text| text.text == title).expect("a visible card").rect.center();
    fixture.advance(1.0).click_at(point).settle();
}

#[trial]
fn replacing_the_recent_card_at_the_same_index_applies_its_settings() {
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let mut first = DocumentOptions::default();
    first.size = craft_behavior::PixelSize::new(912, 640);
    first.pixels_per_inch = 72.0;
    first.unit = craft_ui::runtime::env::UnitKind::Pixels;
    let recent = Rc::new(RefCell::new(vec![first]));
    let (bound, list) = (Rc::clone(&options), Rc::clone(&recent));
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).recent(Bind::bound(&mut *list.borrow_mut())).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    pick(&mut fixture, "912 × 640 px @ 72 ppi");
    assert_eq!(options.borrow().size.width, 912);
    recent.borrow_mut()[0].size = craft_behavior::PixelSize::new(856, 640);
    fixture.idle(8);
    pick(&mut fixture, "856 × 640 px @ 72 ppi");
    assert_eq!(options.borrow().size.width, 856);
}

#[trial]
fn reselecting_letter_after_changing_display_units_keeps_the_new_width() {
    edit_width_in_millimetres(Some("Print"), "Letter");
}

#[trial]
fn reselecting_a_default_size_in_recent_keeps_the_edited_width() {
    edit_width_in_millimetres(None, "Default Size");
}

fn edit_width_in_millimetres(tab: Option<&str>, name: &str) {
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let bound = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    if let Some(label) = tab {
        let target = fixture.by_label(label).expect("preset tab");
        fixture.click(&target).settle();
    }
    pick(&mut fixture, name);
    let original = options.borrow().size;
    let unit = fixture.by_label("Width Unit").expect("the width units");
    fixture.click(&unit).settle();
    pick(&mut fixture, "Millimetres");
    assert_eq!(options.borrow().unit, craft_ui::runtime::env::UnitKind::Millimetres);
    let width = fixture.by_label("Width").expect("the width field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("120").key(Key::Tab, Modifiers::NONE).settle();
    let edited = options.borrow().size;
    assert_ne!(edited.width, original.width);
    pick(&mut fixture, name);
    assert_eq!(options.borrow().size, edited);
}

#[trial]
fn a_replaced_preset_with_the_same_title_loads_its_new_dimensions() {
    use craft_ui::patterns::form_dialogs::{DocumentPreset, DocumentTabs, PresetCategory};

    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let width = Rc::new(std::cell::Cell::new(912));
    let (bound, current) = (Rc::clone(&options), Rc::clone(&width));
    let mut fixture = Fixture::new(move |ui| {
        let preset = DocumentPreset::new("custom", "Banner", current.get(), 640, 72.0).pixel_sized();
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut()))
            .categories(vec![PresetCategory::new("layouts", "Layouts", vec![preset])])
            .tabs(DocumentTabs::Presets)
            .show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    pick(&mut fixture, "Banner");
    assert_eq!(options.borrow().size.width, 912);
    width.set(856);
    fixture.idle(8);
    pick(&mut fixture, "Banner");
    assert_eq!(options.borrow().size.width, 856);
}

#[trial]
fn reselecting_a_default_in_recent_keeps_the_edited_portrait_size() {
    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    let bound = Rc::clone(&options);
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    pick(&mut fixture, "Default Size");
    let unit = fixture.by_label("Width Unit").expect("width units");
    fixture.click(&unit).settle();
    pick(&mut fixture, "Millimetres");
    let original = options.borrow().size;
    let width = fixture.by_label("Width").expect("the width field");
    fixture.click(&width).key(Key::A, Modifiers::COMMAND).type_text("381").key(Key::Tab, Modifiers::NONE).settle();
    let resized = options.borrow().size;
    assert_ne!(resized.width, original.width);
    assert!(resized.width > resized.height);
    let portrait = fixture.by_label("Portrait").expect("portrait orientation");
    fixture.click(&portrait).settle();
    let edited = options.borrow().size;
    assert!(edited.height > edited.width);
    assert_ne!(edited.height, original.width);
    pick(&mut fixture, "Default Size");
    assert_eq!(options.borrow().size, edited);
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
