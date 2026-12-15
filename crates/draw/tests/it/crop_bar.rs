//! The Crop bar's ratio fields: typed values held to their range and reported for the host's alert.

use craft_behavior::kurbo::Size;
use craft_draw::ui::crop::{CropBar, CropBarField, CropDocKey, CropDocument, CropLength, CropRatio, CropSettings, RATIO_MAX, RATIO_MIN};
use craft_host::{AppInfo, Host as TestHost};
use craft_ui::bars::{Bar, BarKind};
use craft_ui::contract::ShowContainer as _;
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::RangeAlert;
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

struct Host {
    settings: CropSettings,
    alerts: Vec<RangeAlert>,
}

#[trial]
fn strict_size_fields_report_the_committing_field_and_its_own_unit_range() {
    struct Host {
        settings: CropSettings,
        recovered: Option<craft_draw::ui::crop::CropBarInvalidDecimalSeparator>,
    }

    let mut settings = CropSettings { ratio: CropRatio::Size, ..CropSettings::default() };
    settings.size.width = Some(CropLength::new(10.0, UnitKind::Pixels));
    settings.size.height = Some(CropLength::new(1.0, UnitKind::Inches));
    let host = Rc::new(RefCell::new(Host { settings, recovered: None }));
    let shown = Rc::clone(&host);
    let document = CropDocument::new(CropDocKey::new(3), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { settings, recovered } = &mut *host;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).strict_decimal_input(true).show(ui);
            if let Some(event) = out.wrong_decimal_separator {
                *recovered = Some(event);
            }
        });
    });
    let i18n = craft_i18n::I18n::from_owned([("en-US".into(), String::new(), String::new())], &["en-US"]).0;
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    fixture.host(Arc::new(TestHost::builder(AppInfo { id: "crop-bar-test", name: "Crop bar test", version: "0" }).i18n(Arc::new(i18n)).build()));
    fixture.room(Vec2::new(1200.0, 300.0));
    fixture.settle();

    type_into(&mut fixture, "Width", "12,5");
    let width_range = {
        let host = host.borrow();
        let event = host.recovered.as_ref().expect("the width recovery event");
        assert_eq!(event.field, CropBarField::SizeWidth);
        assert_eq!(event.alert.typed, 12.0);
        assert_eq!(event.alert.kept, 12.0);
        assert_eq!(event.alert.unit_kind, Some(UnitKind::Pixels));
        assert!(event.alert.range.contains(&event.alert.kept));
        event.alert.range.clone()
    };

    host.borrow_mut().recovered = None;
    let height = fixture.by_label("Height").expect("the height field");
    assert!(height.rect.min.x >= 0.0 && height.rect.max.x <= 1200.0, "the Height control is on screen: {:?}", height.rect);
    let height_name = fixture.tree().name_of(height.node).map(str::to_owned);
    let height_role = fixture.tree().role_of(height.node);
    let height_before = fixture.tree().value_of(height.node).map(str::to_owned);
    fixture.click(&height).settle();
    let height_focus_after_click = fixture.tree().focused_key();
    assert_eq!(height_focus_after_click, Some(height.node), "clicking the on-screen Height SpinButton gives it focus before typing");
    fixture.key(Key::A, Modifiers::COMMAND);
    fixture.type_text("2,5");
    let height_draft = fixture.tree().value_of(height.node).map(str::to_owned);
    let height_focus_after_text = fixture.tree().focused_key();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let (height_event, width_setting, height_setting) = {
        let host = host.borrow();
        (host.recovered.clone(), host.settings.size.width, host.settings.size.height)
    };
    let event = height_event.unwrap_or_else(|| {
        panic!(
            "Height commit did not reach the host: target={:?}, rect={:?}, name={height_name:?}, role={height_role:?}, before={height_before:?}, draft={height_draft:?}, focus_after_click={height_focus_after_click:?}, focus_after_text={height_focus_after_text:?}, focus_node={:?}, width_setting={width_setting:?}, height_setting={height_setting:?}, recovered=None",
            height.node,
            height.rect,
            fixture.tree().focused_key(),
        )
    });
    assert_eq!(event.field, CropBarField::SizeHeight);
    assert_eq!(event.alert.typed, 2.0);
    assert_eq!(event.alert.kept, 2.0);
    assert_eq!(event.alert.unit_kind, Some(UnitKind::Inches));
    assert!(event.alert.range.contains(&event.alert.kept));
    assert_ne!(event.alert.range, width_range, "each W/H field reports its own unit-specific bounds");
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

#[trial]
fn strict_ratio_input_commits_its_leading_number_and_signals_the_host() {
    struct Host {
        settings: CropSettings,
        recovered: Option<craft_draw::ui::crop::CropBarInvalidDecimalSeparator>,
    }

    let host = Rc::new(RefCell::new(Host { settings: CropSettings::default(), recovered: None }));
    let shown = Rc::clone(&host);
    let document = CropDocument::new(CropDocKey::new(2), Size::new(800.0, 600.0), 72.0);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { settings, recovered } = &mut *host;
        Bar::new("Options", BarKind::Options).show(ui, |ui, _| {
            let out = CropBar::new(settings, &document).strict_decimal_input(true).show(ui);
            if let Some(event) = out.wrong_decimal_separator {
                *recovered = Some(event);
            }
        });
    });
    let i18n = craft_i18n::I18n::from_owned([("en-US".into(), String::new(), String::new())], &["en-US"]).0;
    i18n.set_format(craft_i18n::Format::from_tag("en-US"));
    fixture.host(Arc::new(TestHost::builder(AppInfo { id: "crop-ratio-test", name: "Crop ratio test", version: "0" }).i18n(Arc::new(i18n)).build()));
    fixture.settle();

    type_into(&mut fixture, "Width", "12,5");
    let host = host.borrow();
    assert!((host.settings.ratio_fields[0] - 12.0).abs() < 1e-9, "the value kept is the numeric prefix");
    let event = host.recovered.as_ref().expect("the app receives the invalid-entry signal after commit");
    assert_eq!(event.field, CropBarField::RatioWidth);
    assert_eq!(event.alert.typed, 12.0);
    assert_eq!(event.alert.kept, 12.0);
    assert!(event.alert.range.contains(&event.alert.kept));
}
