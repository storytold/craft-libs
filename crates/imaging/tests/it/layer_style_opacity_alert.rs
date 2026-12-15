//! PhotoCraft #14854: a typed Opacity outside 0..=100 or an emptied Opacity on the Blending Options page alerts.

use std::cell::RefCell;
use std::rc::Rc;

use craft_imaging::layer_style::{LayerStyle, LayerStyleDraft, LayerStylePage};
use craft_imaging::ui::layer_style::HostedLayerStyle;
use craft_ui::contract::Role;
use craft_ui::dialog::DialogHost;
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Vec2};

/// The Opacity the style starts at, inside the range and away from both ends.
const START: f32 = 60.0;

fn rig() -> (Fixture, Rc<RefCell<DialogHost>>) {
    let mut style = LayerStyle::default();
    style.blending.opacity = START;
    let mut draft = LayerStyleDraft::new(style);
    draft.page = LayerStylePage::Blending;

    let host = Rc::new(RefCell::new(DialogHost::new()));
    host.borrow_mut().open(HostedLayerStyle::new("Layer Style", draft, ["R", "G", "B"].map(String::from).to_vec()));
    let shown = host.clone();
    let mut fixture = Fixture::new(move |ui| shown.borrow_mut().run(ui));
    fixture.room(Vec2::new(1400.0, 1300.0)).idle(8);
    (fixture, host)
}

fn commit(fixture: &mut Fixture, label: &str, text: &str) -> Target {
    let field = fixture
        .by_role(Role::SPIN_BUTTON)
        .into_iter()
        .find(|node| fixture.tree().name_of(node.node) == Some(label))
        .unwrap_or_else(|| panic!("{label} field"));
    fixture.click(&field).key(Key::A, Modifiers::COMMAND);
    if text.is_empty() {
        fixture.key(Key::Delete, Modifiers::NONE);
    } else {
        fixture.type_text(text);
    }
    fixture.key(Key::Tab, Modifiers::NONE).idle(4);
    field
}

fn opacity(host: &RefCell<DialogHost>) -> Option<f32> {
    Some(host.borrow().get::<HostedLayerStyle>()?.draft().style.blending.opacity)
}

fn alert_message(fixture: &Fixture) -> String {
    let alerts = fixture.by_role(Role::ALERT_DIALOG);
    let [alert] = alerts.as_slice() else { panic!("exactly one alert, got {}", alerts.len()) };
    assert_eq!(fixture.tree().name_of(alert.node), Some("Layer Style"));
    fixture.tree().description_of(alert.node).unwrap_or_default().replace('−', "-")
}

/// OK closes the alert, the style dialog stays open and focus is back in the field.
fn dismiss(fixture: &mut Fixture, host: &RefCell<DialogHost>, field: &Target) {
    fixture.key(Key::Enter, Modifiers::NONE).idle(4);
    assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty(), "the alert closed");
    assert!(host.borrow().get::<HostedLayerStyle>().is_some(), "the style dialog stays open");
    assert_eq!(fixture.tree().focused_key(), field.node, "focus returned to the Opacity field");
}

#[trial]
fn opacity_outside_its_range_is_clamped_with_the_closest_value_alert() {
    for (text, toward_high) in [("150", true), ("-5", false)] {
        let (mut fixture, host) = rig();
        let field = commit(&mut fixture, "Opacity", text);
        let kept = opacity(&host).expect("the dialog is open");
        assert!((0.0..=100.0).contains(&kept), "{text}: {kept} lies inside the range");
        assert!(if toward_high { kept > START } else { kept < START }, "{text}: {kept} moved toward the typed end");
        let message = alert_message(&fixture);
        assert!(message.contains("An integer between 0 and 100 is required. Closest value inserted."), "{text}: {message}");
        dismiss(&mut fixture, &host, &field);
    }
}

#[trial]
fn emptied_opacity_keeps_its_value_with_the_invalid_entry_alert() {
    let (mut fixture, host) = rig();
    let field = commit(&mut fixture, "Opacity", "");
    assert_eq!(opacity(&host), Some(START), "the previous Opacity stays");
    let message = alert_message(&fixture);
    assert!(message.contains("Invalid numeric entry. An integer between 0 and 100 is required. Previous value inserted."), "{message}");
    dismiss(&mut fixture, &host, &field);
}

#[trial]
fn opacity_inside_its_range_or_not_a_number_has_no_alert() {
    for (text, changed) in [("50", true), ("abc", false)] {
        let (mut fixture, host) = rig();
        commit(&mut fixture, "Opacity", text);
        assert_eq!(opacity(&host) != Some(START), changed, "{text} changes the Opacity or not");
        assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty(), "{text} raises no alert");
    }
}

#[trial]
fn fill_opacity_outside_its_range_has_no_alert() {
    let (mut fixture, _host) = rig();
    commit(&mut fixture, "Fill Opacity", "150");
    assert!(fixture.by_role(Role::ALERT_DIALOG).is_empty());
}
