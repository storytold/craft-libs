//! The Crop bar's ratio fields: typed values held to their range and reported for the host's alert.

use craft_behavior::kurbo::Size;
use craft_draw::ui::crop::{CropBar, CropDocKey, CropDocument, CropSettings, RATIO_MAX, RATIO_MIN};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

struct Host {
    settings: CropSettings,
    alerts: Vec<RangeAlert>,
}

fn type_into(fixture: &mut Fixture, label: &str, text: &str) {
    let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Backspace, Modifiers::NONE);
    } else {
        fixture.type_text(text);
    }
    fixture.key(Key::Enter, Modifiers::NONE).settle();
}

#[trial]
fn a_ratio_typed_past_its_range_keeps_the_nearest_end_and_reports_it() {
    let host = Rc::new(RefCell::new(Host { settings: CropSettings::default(), alerts: Vec::new() }));
    let shown = Rc::clone(&host);
    let document = CropDocument::new(CropDocKey::new(1), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let Host { settings, alerts } = &mut *held;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).show(ui);
            alerts.extend(out.out_of_range);
        });
    });
    fixture.settle();
    let width = |host: &Rc<RefCell<Host>>| host.borrow().settings.ratio_fields[0];

    type_into(&mut fixture, "Width", "1.5");
    assert!(host.borrow().alerts.is_empty(), "a ratio inside the range raises no alert");
    let in_range = width(&host);

    type_into(&mut fixture, "Width", "0.125");
    let low = width(&host);
    assert!(low < in_range, "a ratio below the range changes the field, got {low}");
    assert!((low - RATIO_MIN).abs() < 1e-9, "a ratio below the range keeps the lowest end, got {low}");
    assert_eq!(host.borrow().alerts.len(), 1, "a ratio below the range is reported once");
    assert!(host.borrow().alerts[0].range.contains(&low), "the alert names a range holding the kept value");

    type_into(&mut fixture, "Width", "300001");
    let high = width(&host);
    assert!((high - RATIO_MAX).abs() < 1e-9, "a ratio above the range keeps the highest end, got {high}");
    assert_eq!(host.borrow().alerts.len(), 2, "a ratio above the range is reported once");

    type_into(&mut fixture, "Width", "");
    let unset = CropSettings::default().ratio_fields[0];
    assert!((width(&host) - unset).abs() < 1e-9, "an empty field is no value, got {}", width(&host));
    assert_eq!(host.borrow().alerts.len(), 2, "an empty field raises no alert");
}
