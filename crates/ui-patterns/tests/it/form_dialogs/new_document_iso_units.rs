//! Print cards use the paper's own unit until the user chooses a different display unit.

use craft_behavior::MotionMode;
use craft_ui::contract::Bind;
use craft_ui::patterns::form_dialogs::{DocumentOptions, NewDocumentDialog, PresetCategory};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use egui::Vec2;
use std::cell::RefCell;
use std::rc::Rc;

#[trial]
fn iso_print_presets_use_millimetres_without_changing_us_paper() {
    let print = PresetCategory::standard().into_iter().find(|tab| tab.id == "print").expect("Print presets");
    for preset in print.presets {
        let settings = preset.options(300.0, 72.0);
        let unit = if preset.paper.is_some() { UnitKind::Millimetres } else { UnitKind::Inches };
        assert_eq!(settings.unit, unit, "{}", preset.name);
        assert_eq!(settings.paper, preset.paper);
    }

    let options = Rc::new(RefCell::new(DocumentOptions::default()));
    options.borrow_mut().unit = UnitKind::Inches;
    let bound = Rc::clone(&options);
    let mut tab = "print".to_owned();
    let mut fixture = Fixture::new(move |ui| {
        let _ = NewDocumentDialog::new(Bind::bound(&mut *bound.borrow_mut())).tab(Bind::bound(&mut tab)).show(ui);
    });
    fixture.motion(MotionMode::Off).room(Vec2::new(1400.0, 1000.0)).settle();
    assert!(fixture.texts().iter().any(|text| text.text.contains("210 × 297 mm")));
    for (title, unit) in [("A4", UnitKind::Millimetres), ("Letter", UnitKind::Inches)] {
        let point = fixture.texts().iter().find(|text| text.text == title).expect("a print card").rect.center();
        fixture.click_at(point).settle();
        assert_eq!(options.borrow().unit, unit, "{title}");
    }
    options.borrow_mut().unit = UnitKind::Centimetres;
    fixture.settle();
    assert!(fixture.texts().iter().any(|text| text.text.contains("21 × 29.7 cm")));
}
